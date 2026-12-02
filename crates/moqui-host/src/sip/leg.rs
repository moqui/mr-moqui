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

//! A phone leg's media (plans/archive/Comms-Framework.md §5.1, §6.5; the M0 hook points in `rtc/media.rs`): its RTP socket
//! from the `sip-server@rtp-ports` range and one thread, on a 20 ms tick, between that socket and the call's SFU room.
//!
//! - **In.** The phone's RTP is decoded (G.711, G.722 or Opus) and resampled to 48 kHz by
//!   [`moqui_sip::media::PhoneMedia`], and each frame is pushed into the leg's [`PcmSource`]: the browsers hear it as
//!   one more participant, and the room's consumers (the mixer here, the recorder, captions) see it too.
//! - **Out.** A [`Consumer`] of the room's audio feeds an [`AudioRoom`]; each tick its `minus(leg)` (everyone but this
//!   leg, other phone legs included) goes back to the phone, resampled to 8 kHz and encoded, or as RFC 4733 events
//!   while digits are sent. A prompt ([`Prompt`]) is mixed in over it.
//!
//! - **Voicemail** (V2, `voicemail.rs`): a prompt played in place of the rest ([`LegCommand::Play`], told when it ends),
//!   and the phone's decoded audio written as Ogg Opus while a recording goes ([`LegCommand::Record`]).
//! - **Waiting and hold** (V5, `ivr.rs`): a loop (ringback, hold or queue music) sent in place of the room's audio
//!   ([`LegCommand::Loop`]), prompts mixed over it; on hold the phone is not heard in the room ([`LegCommand::Mute`]);
//!   a merge moves the leg to another call's room ([`LegCommand::Move`]).
//!
//! None of this needs a browser in the room. The thread ends when the leg is stopped, when the room closes (the call
//! ended) or when the media node drops the leg; the last two are reported, so the SIP side hangs up.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use moqui_rtc::audio::room::AudioRoom;
use moqui_rtc::audio::{saturate, FRAME};
use moqui_sip::media::{PhoneMedia, Received};
use moqui_sip::sdp::Negotiated;

use super::jingle_media::{Driven, JingleMedia};
use super::voicemail::{RecordPlan, Recorded, Recording};

use crate::rtc::media::{self, Consumer, Kinds, PcmSource};

/// The frames a leg's consumer queues before it drops (a second).
const CONSUMER_QUEUE: usize = 50;
const TICK: Duration = Duration::from_millis(20);
/// The datagrams a leg reads in one tick; a phone sends one a tick, and the rest wait in the socket's buffer, where the
/// kernel drops what it cannot hold (SEC-COM-86).
const MAX_DATAGRAMS_PER_TICK: usize = 64;

/// Audio played to the phone over what it hears, 48 kHz mono: a call's notice (`prompt.rs`), its tones and any
/// recorded speech.
#[derive(Debug, Clone)]
pub(crate) struct Prompt(pub(crate) Arc<[i16]>);

/// A prompt after the one playing, if any, so a joiner's notices (the recording's, then the captions') are each heard
/// whole: what is left of `queue` from `at`, then `next`. The new queue plays from 0.
pub(crate) fn queue_prompt(queue: &mut Vec<i16>, at: &mut usize, next: &[i16]) {
    queue.drain(..(*at).min(queue.len()));
    *at = 0;
    queue.extend_from_slice(next);
}

/// What the leg's thread is told.
pub(crate) enum LegCommand {
    /// The offer and answer settled (an outbound leg's answer, or a re-INVITE's new settlement).
    Settled(Box<Negotiated>),
    Digits(String),
    Prompt(Prompt),
    /// Voicemail (V2, `voicemail.rs`): play this in place of any prompt, and say `Played` with its tag when it ends.
    Play {
        tag: u32,
        prompt: Prompt,
    },
    /// Voicemail: record the phone's audio from now (`Recorded` when it ends).
    Record(Box<RecordPlan>),
    StopRecording,
    /// Plain RTP is taken from this address too: where a registered phone signals from (V4, its NAT's address).
    AllowSource(IpAddr),
    /// V5: this audio, looped, in place of the room's (ringback, hold music, a queue's music); `None` the room again.
    Loop(Option<Prompt>),
    /// V5: the phone is not heard in the room (on hold), or heard again.
    Mute(bool),
    /// V5: the leg's audio joins another room (a merge): its source and consumer move there.
    Move(String),
    /// J5: a Jingle session's answer to its offer (a session-accept's SDP).
    JingleAnswer(String),
    /// J5: a candidate the far end of a Jingle session found later (an SDP `candidate:` value).
    JingleCandidate(String),
    Stop,
}

/// What the leg's thread reports.
#[derive(Debug)]
pub(crate) enum LegNote {
    /// The room closed or the media node dropped the leg: the call or the leg ended.
    Gone {
        leg: String,
    },
    Digit {
        leg: String,
        digit: char,
    },
    /// A voicemail prompt ([`LegCommand::Play`]) played to its end.
    Played {
        leg: String,
        tag: u32,
    },
    /// A voicemail recording ended: stopped, full, failed, or the leg ended.
    Recorded {
        leg: String,
        recorded: Box<Recorded>,
    },
}

/// The UDP ports phone legs take their RTP sockets from.
pub(crate) struct PortRange {
    host: IpAddr,
    low: u16,
    high: u16,
    next: AtomicU16,
}

impl PortRange {
    /// `20000-20999` on `host`.
    pub(crate) fn parse(text: &str, host: IpAddr) -> Result<PortRange, String> {
        let (low, high) = text
            .trim()
            .split_once('-')
            .ok_or_else(|| format!("sip-server@rtp-ports {text} is not a range like 20000-20999"))?;
        let low: u16 = low
            .trim()
            .parse()
            .map_err(|_| format!("sip-server@rtp-ports {text}: {low} is not a port"))?;
        let high: u16 = high
            .trim()
            .parse()
            .map_err(|_| format!("sip-server@rtp-ports {text}: {high} is not a port"))?;
        if low == 0 || high < low {
            return Err(format!("sip-server@rtp-ports {text} is empty"));
        }
        Ok(PortRange {
            host,
            low,
            high,
            next: AtomicU16::new(low),
        })
    }

    /// A socket on the next free port of the range; `None` when every port is taken.
    pub(crate) fn take(&self) -> Option<UdpSocket> {
        let size = u32::from(self.high - self.low) + 1;
        for _ in 0..size {
            let port = self.next.fetch_add(1, Ordering::Relaxed);
            let port = if port < self.low || port > self.high {
                self.next.store(self.low + 1, Ordering::Relaxed);
                self.low
            } else {
                port
            };
            if let Ok(socket) = UdpSocket::bind((self.host, port)) {
                return Some(socket);
            }
        }
        None
    }
}

/// A leg's id in its room: its `callLegId`, without the paired node an engine's key of it has (E12).
fn in_room(leg: &str) -> &str {
    moqui_core::edge::media::split_room(leg).1
}

/// A running leg: its commands, and its thread (stopped when dropped).
pub(crate) struct LegMedia {
    commands: Sender<LegCommand>,
    thread: Option<JoinHandle<()>>,
}

impl LegMedia {
    /// Starts a leg in `room` (the media driver's room of its call) as `leg` (the engine's key of its `callLegId`), on
    /// `socket`. A paired node's room and leg are keyed by node (E12, `moqui_core::edge::media::room_key`); in the room
    /// the leg is its `callLegId` alone, as the browsers know it. `settled` is known for an inbound leg (this side
    /// answered); an outbound leg gets it with its answer.
    pub(crate) fn start(
        room: &str,
        leg: &str,
        socket: UdpSocket,
        settled: Option<Negotiated>,
        notes: tokio::sync::mpsc::UnboundedSender<LegNote>,
    ) -> Result<LegMedia, String> {
        socket.set_nonblocking(true).map_err(|e| e.to_string())?;
        let source = media::add_pcm_source(room, in_room(leg))
            .map_err(|code| format!("the leg's audio did not start: {code}"))?;
        let consumer = media::attach(room, Kinds::Audio, CONSUMER_QUEUE)
            .map_err(|code| format!("the room's audio did not start: {code}"))?;
        let media = match settled {
            Some(settled) => Some(PhoneMedia::new(&settled)?),
            None => None,
        };
        LegMedia::spawn(
            leg,
            socket,
            Transport::Rtp(media.map(Box::new)),
            source,
            consumer,
            notes,
        )
    }

    /// Starts a Jingle leg (J5): as [`LegMedia::start`], its media the str0m session `media` on `socket`.
    pub(crate) fn start_jingle(
        room: &str,
        leg: &str,
        socket: UdpSocket,
        media: JingleMedia,
        notes: tokio::sync::mpsc::UnboundedSender<LegNote>,
    ) -> Result<LegMedia, String> {
        socket.set_nonblocking(true).map_err(|e| e.to_string())?;
        let source = media::add_pcm_source(room, in_room(leg))
            .map_err(|code| format!("the leg's audio did not start: {code}"))?;
        let consumer = media::attach(room, Kinds::Audio, CONSUMER_QUEUE)
            .map_err(|code| format!("the room's audio did not start: {code}"))?;
        LegMedia::spawn(leg, socket, Transport::Jingle(Box::new(media)), source, consumer, notes)
    }

    fn spawn(
        leg: &str,
        socket: UdpSocket,
        media: Transport,
        source: PcmSource,
        consumer: Consumer,
        notes: tokio::sync::mpsc::UnboundedSender<LegNote>,
    ) -> Result<LegMedia, String> {
        let (commands, inbox) = channel();
        let worker = Worker {
            leg: leg.to_string(),
            socket,
            media,
            source,
            consumer,
            room: AudioRoom::new(Default::default()),
            prompt: Vec::new(),
            prompt_at: 0,
            play_tag: None,
            recording: None,
            notes,
            allow: None,
            looped: None,
            loop_at: 0,
            muted: false,
            digits: moqui_sip::dtmf::DigitRate::default(),
        };
        let thread = std::thread::Builder::new()
            .name("moqui-sip-leg".to_string())
            .spawn(move || worker.run(&inbox))
            .map_err(|e| e.to_string())?;
        Ok(LegMedia {
            commands,
            thread: Some(thread),
        })
    }

    pub(crate) fn send(&self, command: LegCommand) {
        let _ = self.commands.send(command);
    }
}

impl Drop for LegMedia {
    fn drop(&mut self) {
        let _ = self.commands.send(LegCommand::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The datagrams waiting on `socket`, at most `max` of them, each given to `each`; how many were read. The rest wait
/// in the socket's buffer for the next tick (SEC-COM-86).
fn read_datagrams(socket: &UdpSocket, buf: &mut [u8], max: usize, mut each: impl FnMut(&[u8], SocketAddr)) -> usize {
    let mut read = 0;
    while read < max {
        let Ok((len, from)) = socket.recv_from(buf) else {
            break;
        };
        each(&buf[..len], from);
        read += 1;
    }
    read
}

/// How a leg's audio crosses the network: RTP (a trunk's or a phone's, plain or SDES, once settled), or a Jingle
/// session's ICE and DTLS-SRTP (J5).
enum Transport {
    Rtp(Option<Box<PhoneMedia>>),
    Jingle(Box<JingleMedia>),
}

struct Worker {
    leg: String,
    socket: UdpSocket,
    media: Transport,
    source: PcmSource,
    consumer: Consumer,
    room: AudioRoom,
    prompt: Vec<i16>,
    prompt_at: usize,
    /// The tag of the voicemail prompt playing, told when it ends.
    play_tag: Option<u32>,
    /// A voicemail being recorded.
    recording: Option<Recording>,
    notes: tokio::sync::mpsc::UnboundedSender<LegNote>,
    /// [`LegCommand::AllowSource`]'s address, for this media and any that replaces it.
    allow: Option<IpAddr>,
    /// V5: the audio sent in place of the room's, and where in it.
    looped: Option<Arc<[i16]>>,
    loop_at: usize,
    /// V5: on hold, the phone's audio does not go to the room.
    muted: bool,
    /// The digits taken this second (SEC-COM-86).
    digits: moqui_sip::dtmf::DigitRate,
}

impl Worker {
    fn run(mut self, inbox: &Receiver<LegCommand>) {
        let mut next = Instant::now() + TICK;
        let mut buf = vec![0u8; 2048];
        let mut pcm = Vec::with_capacity(FRAME);
        // where RTP may go is judged against the address this leg's socket is bound to
        let local = self
            .socket
            .local_addr()
            .map_or(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED), |a| a.ip());
        let mut refused: Option<SocketAddr> = None;
        loop {
            // commands, waiting until the tick
            let wait = next.saturating_duration_since(Instant::now());
            match inbox.recv_timeout(wait) {
                Ok(LegCommand::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(command) => {
                    self.command(command);
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            next += TICK;
            if next + TICK * 10 < Instant::now() {
                // far behind (a stall): start the ticks again from now rather than burst
                next = Instant::now() + TICK;
            }
            // the room's audio
            loop {
                match self.consumer.try_recv() {
                    Ok(event) => self.room.take(&event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.gone();
                        return;
                    }
                }
            }
            // the phone's packets, at most MAX_DATAGRAMS_PER_TICK, and its digits at most a rate
            let (socket, media, digits, notes, leg) =
                (&self.socket, &mut self.media, &mut self.digits, &self.notes, &self.leg);
            read_datagrams(socket, &mut buf, MAX_DATAGRAMS_PER_TICK, |packet, from| match media {
                Transport::Rtp(Some(media)) => {
                    if let Received::Digit(digit) = media.receive(from, packet) {
                        if digits.take(Instant::now()) {
                            let _ = notes.send(LegNote::Digit {
                                leg: leg.clone(),
                                digit,
                            });
                        }
                    }
                }
                Transport::Rtp(None) => {}
                Transport::Jingle(session) => session.receive(from, packet, Instant::now()),
            });
            // a Jingle session's digits (RFC 4733), at most the rate RTP's are
            if let Transport::Jingle(session) = &mut self.media {
                while let Some(digit) = session.take_digit() {
                    if self.digits.take(Instant::now()) {
                        let _ = self.notes.send(LegNote::Digit {
                            leg: self.leg.clone(),
                            digit,
                        });
                    }
                }
            }
            // a Jingle session's timers and what it sends (ICE, DTLS, RTCP), each tick
            if let Transport::Jingle(session) = &mut self.media {
                let socket = &self.socket;
                let driven = session.drive(Instant::now(), |to, datagram| {
                    if let Err(err) = socket.send_to(datagram, to) {
                        tracing::debug!("Jingle leg: a datagram was not sent: {err}");
                    }
                });
                if driven == Driven::Closed {
                    self.gone();
                    return;
                }
            }
            let mixer = self.room.tick();
            let mut out = match self.looped.as_ref().filter(|audio| !audio.is_empty()) {
                Some(audio) => {
                    // the loop in place of the room's audio, from where it was, around its end
                    let mut frame = Vec::with_capacity(FRAME);
                    while frame.len() < FRAME {
                        let at = self.loop_at % audio.len();
                        let take = (FRAME - frame.len()).min(audio.len() - at);
                        frame.extend_from_slice(&audio[at..at + take]);
                        self.loop_at = (at + take) % audio.len();
                    }
                    frame
                }
                None => mixer.minus(in_room(&self.leg)).to_vec(),
            };
            out.resize(FRAME, 0);
            self.mix_prompt(&mut out);
            if let Some(tag) = self.play_tag.filter(|_| self.prompt_at >= self.prompt.len()) {
                self.play_tag = None;
                let _ = self.notes.send(LegNote::Played {
                    leg: self.leg.clone(),
                    tag,
                });
            }
            let media = match &mut self.media {
                Transport::Rtp(Some(media)) => media,
                Transport::Rtp(None) => continue,
                Transport::Jingle(session) => {
                    session.send(&out, Instant::now());
                    let pulled = session.pull(&mut pcm);
                    if !self.heard(pulled, &pcm) {
                        return;
                    }
                    continue;
                }
            };
            if let Some(packet) = media.send(&out) {
                let to = media.remote();
                if !moqui_sip::media::media_target_allowed(to, local) {
                    // the SDP named an address no phone can be (SEC-COM-27)
                    if refused != Some(to) {
                        tracing::warn!("SIP leg {}: no RTP to {to}: not an address a phone can be", self.leg);
                        refused = Some(to);
                    }
                } else if let Err(err) = self.socket.send_to(&packet, to) {
                    tracing::debug!("SIP leg {}: RTP not sent: {err}", self.leg);
                }
            }
            let pulled = media.pull(&mut pcm);
            if !self.heard(pulled, &pcm) {
                return;
            }
        }
    }

    /// The phone's frame of this tick (`pulled` when one came, in `pcm`): recorded for a voicemail, and to the room
    /// unless muted. False when the room closed (the leg is gone).
    fn heard(&mut self, pulled: bool, pcm: &[i16]) -> bool {
        // a voicemail records every tick, a missing packet as silence, so its length is the call's time
        if let Some(recording) = self.recording.as_mut() {
            let frame: &[i16] = if pulled { pcm } else { &[0; FRAME] };
            if !recording.push(frame) {
                self.end_recording();
            }
        }
        if pulled && !self.muted {
            if let Err("closed") = self.source.push(pcm) {
                self.gone();
                return false;
            }
        }
        true
    }

    /// Ends the voicemail recording, if one is going, and reports it.
    fn end_recording(&mut self) {
        if let Some(recording) = self.recording.take() {
            let _ = self.notes.send(LegNote::Recorded {
                leg: self.leg.clone(),
                recorded: Box::new(recording.finish()),
            });
        }
    }

    fn command(&mut self, command: LegCommand) {
        match command {
            LegCommand::Settled(settled) => match &mut self.media {
                Transport::Rtp(Some(media)) if media.takes(&settled) => media.update(&settled),
                Transport::Jingle(_) => {}
                Transport::Rtp(_) => match PhoneMedia::new(&settled) {
                    Ok(mut media) => {
                        if let Some(ip) = self.allow {
                            media.allow_source(ip);
                        }
                        self.media = Transport::Rtp(Some(Box::new(media)));
                    }
                    Err(err) => tracing::warn!("SIP leg {}: its media did not start: {err}", self.leg),
                },
            },
            LegCommand::AllowSource(ip) => {
                self.allow = Some(ip);
                if let Transport::Rtp(Some(media)) = &mut self.media {
                    media.allow_source(ip);
                }
            }
            LegCommand::Digits(digits) => match &mut self.media {
                Transport::Rtp(Some(media)) => {
                    media.send_digits(&digits);
                }
                Transport::Rtp(None) => {}
                Transport::Jingle(session) => session.send_digits(&digits),
            },
            LegCommand::JingleAnswer(answer) => {
                if let Transport::Jingle(session) = &mut self.media {
                    if let Err(err) = session.accept_answer(&answer) {
                        tracing::warn!("Jingle leg {}: {err}", self.leg);
                    }
                }
            }
            LegCommand::JingleCandidate(candidate) => {
                if let Transport::Jingle(session) = &mut self.media {
                    session.add_remote_candidate(&candidate);
                }
            }
            LegCommand::Prompt(prompt) => queue_prompt(&mut self.prompt, &mut self.prompt_at, &prompt.0),
            LegCommand::Play { tag, prompt } => {
                self.prompt = prompt.0.to_vec();
                self.prompt_at = 0;
                self.play_tag = Some(tag);
            }
            LegCommand::Record(plan) => {
                self.end_recording();
                match Recording::start(plan) {
                    Ok(recording) => self.recording = Some(recording),
                    Err(recorded) => {
                        let _ = self.notes.send(LegNote::Recorded {
                            leg: self.leg.clone(),
                            recorded: Box::new(recorded),
                        });
                    }
                }
            }
            LegCommand::StopRecording => self.end_recording(),
            LegCommand::Loop(audio) => {
                self.looped = audio.map(|a| a.0);
                self.loop_at = 0;
            }
            LegCommand::Mute(muted) => self.muted = muted,
            LegCommand::Move(room) => self.move_to(&room),
            LegCommand::Stop => {}
        }
    }

    fn mix_prompt(&mut self, out: &mut [i16]) {
        if self.prompt_at >= self.prompt.len() {
            return;
        }
        let end = (self.prompt_at + out.len()).min(self.prompt.len());
        for (sample, add) in out.iter_mut().zip(&self.prompt[self.prompt_at..end]) {
            *sample = saturate(i32::from(*sample) + i32::from(*add));
        }
        self.prompt_at = end;
    }

    /// Joins another room (a merge): a new source and consumer there; the old ones go when dropped. One that cannot
    /// join stays where it was, logged.
    fn move_to(&mut self, room: &str) {
        let source = match media::add_pcm_source(room, in_room(&self.leg)) {
            Ok(source) => source,
            Err(code) => {
                tracing::warn!("SIP leg {}: not moved to {room}: {code}", self.leg);
                return;
            }
        };
        let consumer = match media::attach(room, Kinds::Audio, CONSUMER_QUEUE) {
            Ok(consumer) => consumer,
            Err(code) => {
                tracing::warn!("SIP leg {}: not moved to {room}: {code}", self.leg);
                return;
            }
        };
        self.source = source;
        self.consumer = consumer;
        self.room = AudioRoom::new(Default::default());
    }

    fn gone(&self) {
        let _ = self.notes.send(LegNote::Gone { leg: self.leg.clone() });
    }
}

impl Drop for Worker {
    /// A leg that ends while a voicemail records (the caller hung up) keeps what was said.
    fn drop(&mut self) {
        self.end_recording();
    }
}

/// The address in the SDP: the configured public one, else the bound one.
pub(crate) fn sdp_address(public: Option<IpAddr>, socket: &UdpSocket) -> Option<SocketAddr> {
    let bound = socket.local_addr().ok()?;
    Some(SocketAddr::new(public.unwrap_or(bound.ip()), bound.port()))
}

#[cfg(test)]
#[path = "leg_tests.rs"]
mod tests;
