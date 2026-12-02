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

//! Jingle calls of a JMP number (plans/archive/JMP-Chat.md J5, D-J8): a call from `<outside>@<gateway>` to a number's JID is a
//! phone call on that number, a `CltPstn` leg as a trunk's, so its route, voicemail, the pair room, recording and
//! captions are a SIP call's. Only the signalling differs: Jingle stanzas over the server's federation
//! (`moqui_core::comms::XmppLink`) in place of SIP, and the media a str0m session (`jingle_media.rs`).
//!
//! - **In.** The gateway proposes (XEP-0353 `propose`), the number's JID answers `proceed` from its resource `moqui`,
//!   and the gateway's `session-initiate` goes to `receive#PhoneCall` with `jingle` and the stream's domain, which
//!   takes it only for a number whose calls are by its JMP bridge (`callsByEnumId` `PcbBridge`) from that bridge's
//!   gateway. The leg rings (`session-info` ringing); answering it sends `session-accept`.
//! - **Out.** A dial with `jingle` proposes to `<outside>@<gateway>`; the gateway's `proceed` names its full JID, which
//!   gets the `session-initiate`; its `session-accept` answers the leg.
//! - **Both.** `transport-info` candidates go to the session; `session-terminate` ends the leg, and a hangup here sends
//!   one; hold and resume are `session-info` (the far end hears hold music, as a trunk's caller does).
//! - The engine and the stream must be on one cluster member: the router hands stanzas only to this process's engine
//!   ([`super::jingle_stanza`]), and a local node federating through an edge node gets no Jingle iqs (J4 refuses them).

use std::net::{IpAddr, Ipv4Addr};
use std::time::Instant;

use moqui_core::edge::owner::Owner;
use moqui_sip::sdp::LocalMedia;
use moqui_xmpp::jids;
use moqui_xmpp::jingle::{iq, Jingle, Jmi};
use moqui_xmpp::minidom::Element;
use moqui_xmpp::session::xml::{attr, iq_result, stanza_error, E};
use serde_json::Value as Json;

use super::jingle_media::JingleMedia;
use super::leg::{self, LegCommand, LegMedia};
use super::{call_service, number, step_token, text, Engine, Leg, RECEIVE_SERVICE};

/// The resource of a number's JID here, which sessions are made with.
const RESOURCE: &str = "moqui";

/// A Jingle leg's signalling.
pub(super) struct JingleSignal {
    pub(super) sid: String,
    /// The far end's JID: its full JID once known, the bare one an outbound proposal went to before.
    pub(super) peer: String,
    /// The number's full JID here.
    pub(super) ours: String,
    /// An inbound leg's answer, sent in `session-accept` when the leg is answered.
    pub(super) answer: Option<String>,
    /// An outbound leg's offer, sent in `session-initiate` once the far end proceeds.
    pub(super) offer: Option<String>,
    /// The session was set up (accepted or initiated): a hangup is a `session-terminate`, before it a JMI retract.
    pub(super) begun: bool,
}

/// Send `stanza` on the server's federation.
fn send(stanza: &Element) {
    match moqui_core::comms::xmpp_link() {
        Some(link) => {
            if let Err(err) = link.send(&String::from(stanza)) {
                tracing::warn!("Jingle: a stanza did not go: {err}");
            }
        }
        None => tracing::warn!("Jingle: XMPP federation is off, a stanza did not go"),
    }
}

fn next_id(prefix: &str) -> String {
    format!("{prefix}-{}", moqui_xmpp::session::xml::random_id())
}

/// A placeholder of a Jingle leg's SIP media, which it never uses.
fn no_sdp() -> LocalMedia {
    LocalMedia::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0, None)
}

impl Engine {
    /// A Jingle stanza (or a JMI message) from `domain` to one of this server's number JIDs.
    pub(super) async fn jingle(&mut self, domain: &str, stanza: Element) {
        if stanza.name() == "message" {
            if let Some(jmi) = Jmi::of_message(&stanza) {
                self.jingle_message(&stanza, jmi);
            }
            return;
        }
        if stanza.name() != "iq" || attr(&stanza, "type") != "set" {
            return;
        }
        let Some(jingle) = Jingle::of_iq(&stanza) else {
            send(&stanza_error(&stanza, "cancel", "service-unavailable", None));
            return;
        };
        let leg = self.jingle_leg(&jingle.sid);
        if jingle.action != "session-initiate" && leg.is_none() {
            let mut error = stanza_error(&stanza, "cancel", "item-not-found", None);
            error.append_child(E::new("unknown-session", moqui_xmpp::jingle::ERRORS).build());
            send(&error);
            return;
        }
        // the iq is acknowledged at once, whatever it leads to (XEP-0166 §6)
        send(&iq_result(&stanza).build());
        match (jingle.action.as_str(), leg) {
            ("session-initiate", None) => self.jingle_incoming(domain, &stanza, jingle).await,
            ("session-initiate", Some(_)) => {}
            ("session-accept", Some(leg)) => {
                let Some(sdp) = jingle.to_sdp() else { return };
                let Some(entry) = self.legs.get(&leg) else { return };
                entry.media.send(LegCommand::JingleAnswer(sdp));
                let room = entry.room.clone();
                if let Some(signal) = self.jingle.get_mut(&leg) {
                    signal.begun = true;
                    signal.peer = attr(&stanza, "from");
                }
                self.note_leg(&room, &leg, "answered", Some(200), "");
            }
            ("session-terminate", Some(leg)) => {
                self.jingle.remove(&leg);
                self.voicemail.remove(&leg);
                self.forget_ivr(&leg);
                if let Some(entry) = self.legs.remove(&leg) {
                    let event = if jingle.reason.as_deref() == Some("busy") {
                        "busy"
                    } else if jingle.reason.as_deref() == Some("decline") {
                        "declined"
                    } else {
                        "ended"
                    };
                    self.note_leg(&entry.room, &leg, event, None, jingle.reason.as_deref().unwrap_or(""));
                }
            }
            ("transport-info", Some(leg)) => {
                let Some(entry) = self.legs.get(&leg) else { return };
                for content in &jingle.contents {
                    for candidate in content.transport.iter().flat_map(|transport| &transport.candidates) {
                        entry.media.send(LegCommand::JingleCandidate(candidate.to_sdp()));
                    }
                }
            }
            _ => {}
        }
    }

    /// The leg of session `sid`.
    fn jingle_leg(&self, sid: &str) -> Option<String> {
        self.jingle
            .iter()
            .find(|(_, signal)| signal.sid == sid)
            .map(|(leg, _)| leg.clone())
    }

    /// A JMI message: a proposal here is proceeded (its session-initiate decides); a proceed to ours gets the
    /// session-initiate; a reject or retract ends a proposal not yet a session.
    fn jingle_message(&mut self, message: &Element, jmi: Jmi) {
        let from = attr(message, "from");
        let to = jids::parse(&attr(message, "to"))
            .map(|to| to.bare())
            .unwrap_or_default();
        match jmi {
            Jmi::Propose { id, audio: true } => {
                let ours = format!("{to}/{RESOURCE}");
                send(&Jmi::Proceed { id }.message(&next_id("jmi"), &ours, &from));
            }
            Jmi::Proceed { id } => {
                let Some(leg) = self.jingle_leg(&id) else { return };
                let Some(signal) = self.jingle.get_mut(&leg) else {
                    return;
                };
                if signal.begun {
                    return;
                }
                let Some(offer) = signal.offer.take() else { return };
                signal.peer = from.clone();
                signal.begun = true;
                let Some(mut initiate) = Jingle::from_sdp(&offer, "session-initiate", &signal.sid, "initiator") else {
                    tracing::warn!("Jingle leg {leg}: its offer made no session");
                    return;
                };
                initiate.initiator = signal.ours.clone();
                send(&iq(&next_id("ji"), &signal.ours, &from, &initiate));
            }
            Jmi::Reject { id } | Jmi::Retract { id } => {
                let Some(leg) = self.jingle_leg(&id) else { return };
                if self.jingle.get(&leg).is_some_and(|signal| signal.begun) {
                    return;
                }
                self.jingle.remove(&leg);
                if let Some(entry) = self.legs.remove(&leg) {
                    self.note_leg(
                        &entry.room,
                        &leg,
                        "declined",
                        Some(603),
                        "the far end declined the call",
                    );
                }
            }
            _ => {}
        }
    }

    /// The gateway's session-initiate: the number's call, as a trunk's INVITE would be (`receive#PhoneCall`).
    async fn jingle_incoming(&mut self, domain: &str, iq_in: &Element, jingle: Jingle) {
        let from = attr(iq_in, "from");
        let to = attr(iq_in, "to");
        let refuse = |reason: &str| {
            let terminate = Jingle {
                action: "session-terminate".to_string(),
                sid: jingle.sid.clone(),
                reason: Some(reason.to_string()),
                ..Jingle::default()
            };
            send(&iq(&next_id("jt"), &to, &from, &terminate));
        };
        let (Some(caller), Some(called)) = (jids::parse(&from), jids::parse(&to)) else {
            return refuse("failed-application");
        };
        let from_number = caller.node.clone().unwrap_or_default();
        let to_number = called.node.clone().unwrap_or_default();
        let Some(offer) = jingle.to_sdp() else {
            return refuse("unsupported-applications");
        };
        let parameters = serde_json::json!({"toNumber": to_number, "fromNumber": from_number, "instanceId": self.own,
            "jingle": true, "fromDomain": domain.to_lowercase()});
        let routed = call_service(&self.factory, Owner::Own, RECEIVE_SERVICE, parameters).await;
        let out = match routed {
            Ok(out) => out,
            Err(err) => {
                tracing::info!("Jingle call from {from} to {to_number} not taken: {err}");
                return refuse(if err.contains("busy") { "busy" } else { "decline" });
            }
        };
        let room = text(&out, "callSessionId");
        let leg = text(&out, "callLegId");
        if room.is_empty() || leg.is_empty() {
            return refuse("decline");
        }
        let started = (|| {
            let socket = self.ports.take().ok_or("no free port in sip-server@rtp-ports")?;
            let candidate = leg::sdp_address(self.public, &socket).ok_or("the media socket has no address")?;
            let local = socket.local_addr().map_err(|err| err.to_string())?;
            let (media, answer) = JingleMedia::answer(&offer, candidate, local, Instant::now())?;
            let media = LegMedia::start_jingle(&room, &leg, socket, media, self.notes_sender())?;
            Ok::<_, String>((media, answer))
        })();
        let (media, answer) = match started {
            Ok(started) => started,
            Err(err) => {
                tracing::warn!("Jingle call {leg}: its media did not start: {err}");
                self.note_leg(&room, &leg, "failed", Some(503), &err);
                return refuse("failed-application");
            }
        };
        let ours = if called.resource.is_some() {
            to.clone()
        } else {
            format!("{}/{RESOURCE}", called.bare())
        };
        self.legs.insert(
            leg.clone(),
            Leg {
                room: room.clone(),
                media,
                local: no_sdp(),
                caller: from_number.clone(),
                dialed: to_number,
                answered: false,
                device: None,
                srtp_local: None,
                sip_answered: false,
                held: false,
            },
        );
        self.jingle.insert(
            leg.clone(),
            JingleSignal {
                sid: jingle.sid.clone(),
                peer: from.clone(),
                ours: ours.clone(),
                answer: Some(answer),
                offer: None,
                begun: false,
            },
        );
        let ringing = Jingle {
            action: "session-info".to_string(),
            sid: jingle.sid.clone(),
            info: Some("ringing".to_string()),
            ..Jingle::default()
        };
        send(&iq(&next_id("jr"), &ours, &from, &ringing));
        // as a trunk's call: an IVR menu or a queue answers it itself, else voicemail or a ring timer
        if let Some(answer) = out.get("ivr").filter(|a| a.is_object()).cloned() {
            self.start_ivr(&leg, answer);
            return;
        }
        let voicemail_now = Some(text(&out, "voicemail")).filter(|v| !v.is_empty());
        let ring_seconds = number(&out, "voicemailSeconds").filter(|s| *s > 0);
        let step = step_token(&out);
        match (voicemail_now, ring_seconds) {
            (Some(reason), _) => self.start_voicemail(&leg, &reason, step),
            (None, Some(seconds)) => self.ring_timer(&leg, seconds, step),
            (None, None) => {}
        }
    }

    /// Answer a Jingle leg (`answer_leg`): its `session-accept`, once.
    pub(super) fn jingle_answer(&mut self, leg: &str) -> Result<(), String> {
        let Some(signal) = self.jingle.get_mut(leg) else {
            return Err("no Jingle session".to_string());
        };
        let Some(answer) = signal.answer.take() else {
            return Ok(());
        };
        let Some(mut accept) = Jingle::from_sdp(&answer, "session-accept", &signal.sid, "initiator") else {
            return Err("the answer made no session".to_string());
        };
        accept.responder = signal.ours.clone();
        signal.begun = true;
        send(&iq(&next_id("ja"), &signal.ours, &signal.peer, &accept));
        Ok(())
    }

    /// End a Jingle leg's signalling: `session-terminate` once begun, else the proposal retracted. False when the leg
    /// is not a Jingle one (a SIP hangup is the caller's).
    pub(super) fn jingle_hangup(&mut self, leg: &str) -> bool {
        let Some(signal) = self.jingle.remove(leg) else {
            return false;
        };
        if signal.begun {
            let terminate = Jingle {
                action: "session-terminate".to_string(),
                sid: signal.sid,
                reason: Some("success".to_string()),
                ..Jingle::default()
            };
            send(&iq(&next_id("jt"), &signal.ours, &signal.peer, &terminate));
        } else if signal.offer.is_some() {
            send(&Jmi::Retract { id: signal.sid }.message(&next_id("jmi"), &signal.ours, &signal.peer));
        } else {
            // an inbound call refused before it was answered
            let terminate = Jingle {
                action: "session-terminate".to_string(),
                sid: signal.sid,
                reason: Some("decline".to_string()),
                ..Jingle::default()
            };
            send(&iq(&next_id("jt"), &signal.ours, &signal.peer, &terminate));
        }
        true
    }

    /// Hold or resume a Jingle leg toward the far end (`session-info`); false when it is not one.
    pub(super) fn jingle_hold(&self, leg: &str, hold: bool) -> bool {
        let Some(signal) = self.jingle.get(leg) else {
            return false;
        };
        if signal.begun {
            let info = Jingle {
                action: "session-info".to_string(),
                sid: signal.sid.clone(),
                info: Some(if hold { "hold" } else { "active" }.to_string()),
                ..Jingle::default()
            };
            send(&iq(&next_id("jh"), &signal.ours, &signal.peer, &info));
        }
        true
    }

    /// A dial through the number's JMP bridge (`jingle`): proposed to `jingleTo` (`<outside>@<gateway>`) from
    /// `jingleFrom` (the number's JID), the leg's media offered at once.
    pub(super) fn dial_jingle(&mut self, body: &Json) {
        let room = text(body, "callSessionId");
        let leg = text(body, "callLegId");
        let peer = text(body, "jingleTo");
        let from = text(body, "jingleFrom");
        if peer.is_empty() || from.is_empty() {
            self.note_leg(&room, &leg, "failed", Some(403), "a Jingle dial names its JIDs");
            return;
        }
        if self.max_concurrent > 0 && self.legs.len() >= self.max_concurrent {
            self.note_leg(&room, &leg, "failed", Some(403), "tooManyCalls");
            return;
        }
        let started = (|| {
            let socket = self.ports.take().ok_or("no free port in sip-server@rtp-ports")?;
            let candidate = leg::sdp_address(self.public, &socket).ok_or("the media socket has no address")?;
            let local = socket.local_addr().map_err(|err| err.to_string())?;
            let (media, offer) = JingleMedia::offer(candidate, local, Instant::now())?;
            let media = LegMedia::start_jingle(&room, &leg, socket, media, self.notes_sender())?;
            Ok::<_, String>((media, offer))
        })();
        let (media, offer) = match started {
            Ok(started) => started,
            Err(err) => {
                tracing::warn!("Jingle call {leg}: its media did not start: {err}");
                self.note_leg(&room, &leg, "failed", Some(503), &err);
                return;
            }
        };
        let sid = next_id("moqui");
        let ours = format!("{from}/{RESOURCE}");
        self.legs.insert(
            leg.clone(),
            Leg {
                room,
                media,
                local: no_sdp(),
                caller: String::new(),
                dialed: text(body, "toNumber"),
                answered: true,
                device: None,
                srtp_local: None,
                sip_answered: true,
                held: false,
            },
        );
        self.jingle.insert(
            leg,
            JingleSignal {
                sid: sid.clone(),
                peer: peer.clone(),
                ours: ours.clone(),
                answer: None,
                offer: Some(offer),
                begun: false,
            },
        );
        send(&Jmi::Propose { id: sid, audio: true }.message(&next_id("jmi"), &ours, &peer));
    }
}

/// Whether `stanza` to a number's JID is the SIP engine's: a Jingle iq, or a JMI message.
pub(crate) fn is_jingle(stanza: &Element) -> bool {
    match stanza.name() {
        "iq" => stanza.has_child("jingle", moqui_xmpp::jingle::NS),
        "message" => stanza.children().any(|child| child.ns() == moqui_xmpp::jingle::JMI),
        _ => false,
    }
}
