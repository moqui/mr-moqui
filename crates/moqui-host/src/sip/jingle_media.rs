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
//! 48 kHz, what goes out the other way. Telephone events (RFC 4733) are not read yet (JMP-Chat2 JC3 checks what
//! Cheogram sends).

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::Instant;

use moqui_rtc::audio::codec::{by_name, Codec as AudioCodec};
use moqui_rtc::audio::resample::Resampler;
use moqui_rtc::audio::{FRAME, RATE};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::format::Codec;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

/// The frames heard and not yet pulled that are kept; past this the oldest go (a burst after a stall).
const HEARD_MAX: usize = 10;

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
    negotiated: Option<Negotiated>,
    heard: VecDeque<Vec<i16>>,
    /// The RTP time of the next frame sent, in the codec's clock.
    sent_time: u64,
    closed: bool,
}

fn new_rtc(candidate: SocketAddr, now: Instant) -> Result<Rtc, String> {
    let mut rtc = Rtc::builder()
        .clear_codecs()
        .enable_opus(true, false)
        .enable_pcmu(true, false)
        .enable_pcma(true, false)
        .build(now);
    let candidate = Candidate::host(candidate, "udp").map_err(|err| format!("no host candidate: {err}"))?;
    rtc.add_local_candidate(candidate);
    Ok(rtc)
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
        local: SocketAddr,
        now: Instant,
    ) -> Result<(JingleMedia, String), String> {
        let mut rtc = new_rtc(candidate, now)?;
        let offer = SdpOffer::from_sdp_string(offer).map_err(|err| format!("the offer is not one: {err}"))?;
        let answer = rtc
            .sdp_api()
            .accept_offer(offer)
            .map_err(|err| format!("the offer was not taken: {err}"))?;
        let answer = answer.to_sdp_string();
        let mut media = JingleMedia::with(rtc, local);
        media.mid = audio_mid(&answer);
        Ok((media, answer))
    }

    /// The caller's media: its offer of audio both ways, with the host candidate `candidate`.
    pub(crate) fn offer(
        candidate: SocketAddr,
        local: SocketAddr,
        now: Instant,
    ) -> Result<(JingleMedia, String), String> {
        let mut rtc = new_rtc(candidate, now)?;
        let mut change = rtc.sdp_api();
        let mid = change.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
        let (offer, pending) = change.apply().ok_or_else(|| "no offer was made".to_string())?;
        let mut media = JingleMedia::with(rtc, local);
        media.mid = Some(mid);
        media.pending = Some(pending);
        Ok((media, offer.to_sdp_string()))
    }

    fn with(rtc: Rtc, local: SocketAddr) -> JingleMedia {
        JingleMedia {
            rtc,
            mid: None,
            pending: None,
            local,
            negotiated: None,
            heard: VecDeque::new(),
            sent_time: 0,
            closed: false,
        }
    }

    /// The far end's answer to the offer (a session-accept's SDP).
    pub(crate) fn accept_answer(&mut self, answer: &str) -> Result<(), String> {
        let pending = self.pending.take().ok_or_else(|| "no offer is pending".to_string())?;
        let answer = SdpAnswer::from_sdp_string(answer).map_err(|err| format!("the answer is not one: {err}"))?;
        self.rtc
            .sdp_api()
            .accept_answer(pending, answer)
            .map_err(|err| format!("the answer was not taken: {err}"))
    }

    /// A candidate the far end found later (a transport-info's, as an SDP `candidate:` value).
    pub(crate) fn add_remote_candidate(&mut self, line: &str) {
        match Candidate::from_sdp_string(line.trim().trim_start_matches("a=")) {
            Ok(candidate) => self.rtc.add_remote_candidate(candidate),
            Err(err) => tracing::debug!("Jingle: a remote candidate was not taken: {err}"),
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
        let Some(writer) = self.rtc.writer(mid) else { return };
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
                Ok(Output::Event(Event::MediaData(data))) => self.heard_data(&data.data, data.params.spec().codec),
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
