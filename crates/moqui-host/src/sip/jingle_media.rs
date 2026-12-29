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

//! A Jingle leg's media (plans/archive/JMP-Chat.md J5): a str0m `Rtc` as a full ICE agent with DTLS-SRTP on the leg's own UDP
//! socket from `sip-server@rtp-ports`, in place of `moqui_sip::media::PhoneMedia`'s plain RTP or SDES. The leg's thread
//! (`leg.rs`) drives it on its tick as it does RTP: datagrams in, a frame out, a frame pulled; the room, prompts,
//! voicemail, hold and moves are the leg's as for any phone leg.
//!
//! The session's codec is the first of Opus, PCMU and PCMA the far end took; what comes in is decoded and resampled to
//! 48 kHz, what goes out the other way. Telephone events (RFC 4733, `telephone-event` at 48 and 8 kHz) are read into
//! digits ([`JingleMedia::take_digit`]) and sent for the leg's digits ([`JingleMedia::send_digits`]), so IVR keys and
//! voicemail PINs work on a Jingle leg (plans/JMP-Chat2.md JC2). Behind a NAT, `sip-server@stun-server` gives the leg a
//! server-reflexive candidate besides its host one ([`reflexive`]).

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

use moqui_rtc::audio::codec::{by_name, Codec as AudioCodec};
use moqui_rtc::audio::resample::Resampler;
use moqui_rtc::audio::{FRAME, RATE};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::format::{Codec, CodecExtra, FormatParams};
use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid, Pt, TelephoneEvent};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

/// The frames heard and not yet pulled that are kept; past this the oldest go (a burst after a stall).
const HEARD_MAX: usize = 10;
/// The digits heard and not yet taken, and the digits to send, that are kept.
const DIGITS_MAX: usize = 32;
/// How long a digit sent lasts, and the time from one digit's start to the next's.
const DIGIT_LENGTH: Duration = Duration::from_millis(100);
const DIGIT_EVERY: Duration = Duration::from_millis(180);
/// The far end's addresses a leg checks, all its candidates together: its interfaces, a NAT's and its relays'.
const CANDIDATES_MAX: usize = 32;
/// How long the STUN server has to answer, each of two tries.
const STUN_WAIT: Duration = Duration::from_millis(500);

/// The negotiated codec, its payload type and the resamplers to and from 48 kHz.
struct Negotiated {
    pt: Pt,
    codec: Box<dyn AudioCodec>,
    clock: u32,
    up: Option<Resampler>,
    down: Option<Resampler>,
}

/// What a tick of the media did besides its datagrams.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Driven {
    Running,
    /// ICE gave up, or the far end closed: the leg is over.
    Closed,
}

pub(crate) struct JingleMedia {
    rtc: Rtc,
    mid: Option<Mid>,
    pending: Option<SdpPendingOffer>,
    /// The leg's socket's bound address, where datagrams arrive.
    local: SocketAddr,
    remotes: Remotes,
    negotiated: Option<Negotiated>,
    heard: VecDeque<Vec<i16>>,
    /// The RTP time of the next frame sent, in the codec's clock.
    sent_time: u64,
    closed: bool,
    /// Digits heard (RFC 4733), and the RTP time of the last event taken, so its repeats are one digit.
    digits_heard: VecDeque<char>,
    last_event: Option<u64>,
    /// Digits to send, and when the last one began.
    digits_out: VecDeque<u8>,
    last_digit: Option<Instant>,
}

fn new_rtc(candidate: SocketAddr, reflexive: Option<SocketAddr>, now: Instant) -> Result<Rtc, String> {
    let mut config = Rtc::builder()
        .clear_codecs()
        .enable_opus(true, false)
        .enable_pcmu(true, false)
        .enable_pcma(true, false);
    // telephone events beside each audio clock (Opus 48 kHz, G.711 8 kHz), events 0-16
    for (pt, clock) in [(101u8, Frequency::FORTY_EIGHT_KHZ), (126, Frequency::EIGHT_KHZ)] {
        config.codec_config().add_config(
            pt.into(),
            None,
            Codec::Tele,
            clock,
            None,
            FormatParams::parse_line("0-16"),
        );
    }
    let mut rtc = config.build(now);
    let host = Candidate::host(candidate, "udp").map_err(|err| format!("no host candidate: {err}"))?;
    rtc.add_local_candidate(host);
    // the address a NAT gives the socket, from the STUN server
    if let Some(mapped) = reflexive.filter(|mapped| *mapped != candidate && mapped.is_ipv4() == candidate.is_ipv4()) {
        match Candidate::server_reflexive(mapped, candidate, "udp") {
            Ok(reflexive) => {
                rtc.add_local_candidate(reflexive);
            }
            Err(err) => tracing::debug!("Jingle: no server-reflexive candidate: {err}"),
        }
    }
    Ok(rtc)
}

/// The far end's candidates a leg took. They name any address, and ICE sends its checks to each, so one is taken as RTP
/// goes to an SDP's address ([`moqui_sip::media::media_target_allowed`]), and at most [`CANDIDATES_MAX`] of them. One
/// the leg can never use does not count: of RTCP's own component (it goes with the RTP), over TCP, or of the address family its socket has not.
struct Remotes {
    /// The address the leg's socket is bound to.
    local: IpAddr,
    taken: Vec<SocketAddr>,
}

impl Remotes {
    fn new(local: SocketAddr) -> Remotes {
        Remotes {
            local: local.ip(),
            taken: Vec::new(),
        }
    }

    /// The candidate of `line` (an SDP `candidate:` value), when the leg takes it; one told again is.
    fn take(&mut self, line: &str) -> Option<Candidate> {
        let candidate = match Candidate::from_sdp_string(line.trim().trim_start_matches("a=")) {
            Ok(candidate) => candidate,
            Err(err) => {
                tracing::debug!("Jingle: a remote candidate was not taken: {err}");
                return None;
            }
        };
        let to = candidate.addr();
        let component = line.split_whitespace().nth(1).unwrap_or_default();
        let is_rtp = component == "1";
        let same_family = to.ip().to_canonical().is_ipv4() == self.local.to_canonical().is_ipv4();
        if !is_rtp || !same_family || candidate.proto() != Protocol::Udp {
            tracing::debug!(
                "Jingle: a remote candidate was not taken: it is of component {component:?} over {:?}, and the leg takes \
                 component 1 over UDP, at an address of its socket's kind",
                candidate.proto()
            );
            return None;
        }
        if !moqui_sip::media::media_target_allowed(to, self.local) {
            tracing::debug!("Jingle: a remote candidate was not taken: {to} is no address a phone can be at");
            return None;
        }
        if !self.taken.contains(&to) {
            if self.taken.len() >= CANDIDATES_MAX {
                tracing::debug!("Jingle: a remote candidate was not taken: the leg has {CANDIDATES_MAX}");
                return None;
            }
            self.taken.push(to);
        }
        Some(candidate)
    }

    /// `sdp` with only the candidates the leg takes.
    fn of_sdp(&mut self, sdp: &str) -> String {
        let mut kept = String::with_capacity(sdp.len());
        for line in sdp.split_inclusive('\n') {
            if !line.starts_with("a=candidate:") || self.take(line).is_some() {
                kept.push_str(line);
            }
        }
        kept
    }
}

/// The digit of a telephone event's code (RFC 4733 §3.2).
fn digit_of(event: u8) -> Option<char> {
    match event {
        0..=9 => char::from_digit(u32::from(event), 10),
        10 => Some('*'),
        11 => Some('#'),
        12..=15 => Some(char::from(b'A' + (event - 12))),
        _ => None,
    }
}

/// A digit's telephone event code.
fn event_of(digit: char) -> Option<u8> {
    match digit.to_ascii_uppercase() {
        digit @ '0'..='9' => digit.to_digit(10).and_then(|d| u8::try_from(d).ok()),
        '*' => Some(10),
        '#' => Some(11),
        digit @ 'A'..='D' => Some(12 + (digit as u8 - b'A')),
        _ => None,
    }
}

/// The address `server` (a STUN server, `host:port` or `host` for 3478) sees `socket` at: its server-reflexive
/// address, or none when it does not answer in time. Blocks for up to twice [`STUN_WAIT`]; the socket is left blocking
/// (the leg's thread makes it non-blocking).
pub(crate) fn reflexive(socket: &UdpSocket, server: &str) -> Option<SocketAddr> {
    let with_port = server.parse::<SocketAddr>().is_ok()
        || server
            .rsplit_once(':')
            .is_some_and(|(host, port)| !host.is_empty() && !host.contains(':') && port.parse::<u16>().is_ok());
    let target = if with_port {
        server.to_string()
    } else {
        format!("{server}:3478")
    };
    let local = socket.local_addr().ok()?;
    let to = target
        .to_socket_addrs()
        .ok()?
        .find(|address| address.is_ipv4() == local.is_ipv4())?;
    socket.set_nonblocking(false).ok()?;
    socket.set_read_timeout(Some(STUN_WAIT)).ok()?;
    let mut buf = [0u8; 1024];
    for _ in 0..2 {
        let mut transaction = [0u8; 12];
        aws_lc_rs::rand::SecureRandom::fill(&aws_lc_rs::rand::SystemRandom::new(), &mut transaction).ok()?;
        socket
            .send_to(&moqui_sip::stun::binding_request(&transaction), to)
            .ok()?;
        let deadline = Instant::now() + STUN_WAIT;
        while Instant::now() < deadline {
            let Ok((n, from)) = socket.recv_from(&mut buf) else {
                break;
            };
            if from != to {
                continue;
            }
            if let Some(mapped) = moqui_sip::stun::mapped_address(&buf[..n], &transaction) {
                return Some(mapped);
            }
        }
    }
    tracing::info!("Jingle: the STUN server {target} did not answer: no server-reflexive candidate");
    None
}

/// The `a=mid` of an SDP's first audio section.
fn audio_mid(sdp: &str) -> Option<Mid> {
    let mut in_audio = false;
    for line in sdp.lines() {
        let line = line.trim();
        if let Some(media) = line.strip_prefix("m=") {
            in_audio = media.starts_with("audio ");
        } else if in_audio {
            if let Some(mid) = line.strip_prefix("a=mid:") {
                return Some(Mid::from(mid.trim()));
            }
        }
    }
    None
}

impl JingleMedia {
    /// The callee's media for `offer` (a session-initiate's SDP): its answer, with the host candidate `candidate` (the
    /// leg socket's public address) and the socket bound at `local`.
    pub(crate) fn answer(
        offer: &str,
        candidate: SocketAddr,
        reflexive: Option<SocketAddr>,
        local: SocketAddr,
        now: Instant,
    ) -> Result<(JingleMedia, String), String> {
        let mut rtc = new_rtc(candidate, reflexive, now)?;
        let mut remotes = Remotes::new(local);
        let offer =
            SdpOffer::from_sdp_string(&remotes.of_sdp(offer)).map_err(|err| format!("the offer is not one: {err}"))?;
        let answer = rtc
            .sdp_api()
            .accept_offer(offer)
            .map_err(|err| format!("the offer was not taken: {err}"))?;
        let answer = answer.to_sdp_string();
        let mut media = JingleMedia::with(rtc, local, remotes);
        media.mid = audio_mid(&answer);
        Ok((media, answer))
    }

    /// The caller's media: its offer of audio both ways, with the host candidate `candidate` (and the server-reflexive
    /// one, `reflexive`).
    pub(crate) fn offer(
        candidate: SocketAddr,
        reflexive: Option<SocketAddr>,
        local: SocketAddr,
        now: Instant,
    ) -> Result<(JingleMedia, String), String> {
        let mut rtc = new_rtc(candidate, reflexive, now)?;
        let mut change = rtc.sdp_api();
        let mid = change.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
        let (offer, pending) = change.apply().ok_or_else(|| "no offer was made".to_string())?;
        let mut media = JingleMedia::with(rtc, local, Remotes::new(local));
        media.mid = Some(mid);
        media.pending = Some(pending);
        Ok((media, offer.to_sdp_string()))
    }

    fn with(rtc: Rtc, local: SocketAddr, remotes: Remotes) -> JingleMedia {
        JingleMedia {
            rtc,
            mid: None,
            pending: None,
            local,
            remotes,
            negotiated: None,
            heard: VecDeque::new(),
            sent_time: 0,
            closed: false,
            digits_heard: VecDeque::new(),
            last_event: None,
            digits_out: VecDeque::new(),
            last_digit: None,
        }
    }

    /// Queue `digits` to send as telephone events (RFC 4733), one at a time with the frames; others are left out.
    pub(crate) fn send_digits(&mut self, digits: &str) {
        for event in digits.chars().filter_map(event_of) {
            if self.digits_out.len() < DIGITS_MAX {
                self.digits_out.push_back(event);
            }
        }
    }

    /// The next digit the far end pressed, once.
    pub(crate) fn take_digit(&mut self) -> Option<char> {
        self.digits_heard.pop_front()
    }

    /// The far end's answer to the offer (a session-accept's SDP).
    pub(crate) fn accept_answer(&mut self, answer: &str) -> Result<(), String> {
        let pending = self.pending.take().ok_or_else(|| "no offer is pending".to_string())?;
        let answer = SdpAnswer::from_sdp_string(&self.remotes.of_sdp(answer))
            .map_err(|err| format!("the answer is not one: {err}"))?;
        self.rtc
            .sdp_api()
            .accept_answer(pending, answer)
            .map_err(|err| format!("the answer was not taken: {err}"))
    }

    /// A candidate the far end found later (a transport-info's, as an SDP `candidate:` value).
    pub(crate) fn add_remote_candidate(&mut self, line: &str) {
        if let Some(candidate) = self.remotes.take(line) {
            self.rtc.add_remote_candidate(candidate);
        }
    }

    /// A datagram from `from` on the leg's socket.
    pub(crate) fn receive(&mut self, from: SocketAddr, packet: &[u8], now: Instant) {
        let Ok(contents) = packet.try_into() else {
            return;
        };
        let receive = Receive {
            proto: Protocol::Udp,
            source: from,
            destination: self.local,
            contents,
        };
        if let Err(err) = self.rtc.handle_input(Input::Receive(now, receive)) {
            tracing::debug!("Jingle: a datagram was not taken: {err}");
        }
    }

    /// The codec the session settled on, chosen once it has.
    fn negotiated(&mut self) -> Option<&mut Negotiated> {
        if self.negotiated.is_none() {
            let mid = self.mid?;
            let writer = self.rtc.writer(mid)?;
            let chosen = writer
                .payload_params()
                .map(|params| (params.pt(), params.spec().codec, params.spec().clock_rate.get()))
                .find(|(_, codec, _)| matches!(codec, Codec::Opus))
                .or_else(|| {
                    writer
                        .payload_params()
                        .map(|params| (params.pt(), params.spec().codec, params.spec().clock_rate.get()))
                        .find(|(_, codec, _)| matches!(codec, Codec::PCMU | Codec::PCMA))
                });
            let (pt, codec, clock) = chosen?;
            let name = match codec {
                Codec::Opus => "opus",
                Codec::PCMU => "pcmu",
                _ => "pcma",
            };
            let codec = by_name(name)?;
            let rate = codec.rate();
            let (up, down) = if rate == RATE {
                (None, None)
            } else {
                (Some(Resampler::new(rate, RATE)), Some(Resampler::new(RATE, rate)))
            };
            self.negotiated = Some(Negotiated {
                pt,
                codec,
                clock,
                up,
                down,
            });
        }
        self.negotiated.as_mut()
    }

    /// A 48 kHz frame to the far end, once the session settled and connected.
    pub(crate) fn send(&mut self, frame: &[i16], now: Instant) {
        let Some(mid) = self.mid else { return };
        let time = self.sent_time;
        let Some(negotiated) = self.negotiated() else { return };
        let mut pcm = Vec::with_capacity(FRAME);
        match negotiated.down.as_mut() {
            Some(down) => down.process(frame, &mut pcm),
            None => pcm.extend_from_slice(frame),
        }
        let mut payload = Vec::with_capacity(160);
        if let Err(err) = negotiated.codec.encode(&pcm, &mut payload) {
            tracing::debug!("Jingle: a frame was not encoded: {err}");
            return;
        }
        let (pt, clock) = (negotiated.pt, negotiated.clock);
        let step = u64::from(clock) / 50;
        self.sent_time = time.wrapping_add(step);
        // a digit to send, its time come: its telephone event with this frame
        let digit = self.digits_out.front().copied().filter(|_| {
            self.last_digit
                .is_none_or(|last| now.duration_since(last) >= DIGIT_EVERY)
        });
        let Some(mut writer) = self.rtc.writer(mid) else { return };
        if let Some(event) = digit {
            self.digits_out.pop_front();
            self.last_digit = Some(now);
            // the whole event: str0m sends its updates and its final report
            writer = writer.telephone_event(TelephoneEvent {
                event,
                end: true,
                volume: 10,
                duration: DIGIT_LENGTH,
            });
        }
        if let Err(err) = writer.write(
            pt,
            now,
            MediaTime::new(time, Frequency::new(clock).unwrap_or(Frequency::FORTY_EIGHT_KHZ)),
            payload,
        ) {
            tracing::debug!("Jingle: a frame was not sent: {err}");
        }
    }

    /// The far end's next 48 kHz frame, when one came.
    pub(crate) fn pull(&mut self, pcm: &mut Vec<i16>) -> bool {
        match self.heard.pop_front() {
            Some(frame) => {
                pcm.clear();
                pcm.extend_from_slice(&frame);
                pcm.resize(FRAME, 0);
                true
            }
            None => false,
        }
    }

    /// Run the session to `now`: its timers, then what it has to send (each datagram given to `transmit`) and its events.
    pub(crate) fn drive(&mut self, now: Instant, mut transmit: impl FnMut(SocketAddr, &[u8])) -> Driven {
        if self.closed {
            return Driven::Closed;
        }
        if let Err(err) = self.rtc.handle_input(Input::Timeout(now)) {
            tracing::debug!("Jingle: the session's timer failed: {err}");
        }
        loop {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(_)) => break,
                Err(err) => {
                    tracing::debug!("Jingle: the session stopped: {err}");
                    self.closed = true;
                    break;
                }
                Ok(Output::Transmit(datagram)) => transmit(datagram.destination, &datagram.contents),
                Ok(Output::Event(Event::MediaData(data))) => {
                    if let CodecExtra::Tele(event) = data.codec_extra {
                        self.heard_event(event.event, data.time.numer());
                    } else {
                        self.heard_data(&data.data, data.params.spec().codec);
                    }
                }
                Ok(Output::Event(Event::IceConnectionStateChange(IceConnectionState::Disconnected))) => {
                    tracing::info!("Jingle: ICE lost the far end");
                    self.closed = true;
                }
                Ok(Output::Event(Event::Connected)) => tracing::debug!("Jingle: connected"),
                Ok(Output::Event(Event::MediaAdded(added))) if added.kind == MediaKind::Audio && self.mid.is_none() => {
                    self.mid = Some(added.mid);
                }
                Ok(Output::Event(_)) => {}
            }
        }
        if self.closed || !self.rtc.is_alive() {
            self.closed = true;
            return Driven::Closed;
        }
        Driven::Running
    }

    /// A telephone event's report: its first report of an event (a new RTP time) is a digit; its updates and its
    /// repeated end are not.
    fn heard_event(&mut self, event: u8, time: u64) {
        if self.last_event == Some(time) {
            return;
        }
        self.last_event = Some(time);
        if let Some(digit) = digit_of(event) {
            if self.digits_heard.len() < DIGITS_MAX {
                self.digits_heard.push_back(digit);
            }
        }
    }

    fn heard_data(&mut self, data: &[u8], codec: Codec) {
        if !matches!(codec, Codec::Opus | Codec::PCMU | Codec::PCMA) {
            return;
        }
        let Some(negotiated) = self.negotiated() else { return };
        let mut decoded = Vec::with_capacity(FRAME);
        if let Err(err) = negotiated.codec.decode(data, &mut decoded) {
            tracing::debug!("Jingle: a frame was not decoded: {err}");
            return;
        }
        let frame = match negotiated.up.as_mut() {
            Some(up) => {
                let mut frame = Vec::with_capacity(FRAME);
                up.process(&decoded, &mut frame);
                frame
            }
            None => decoded,
        };
        if self.heard.len() >= HEARD_MAX {
            self.heard.pop_front();
        }
        self.heard.push_back(frame);
    }
}

#[cfg(test)]
#[path = "jingle_media_tests.rs"]
mod tests;
