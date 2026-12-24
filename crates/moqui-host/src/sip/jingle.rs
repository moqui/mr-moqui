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

//! Jingle calls of a JMP number (plans/archive/JMP-Chat.md J5, D-J8): a call from `<outside>@<gateway>` to a number is
//! a phone call on that number, a `CltPstn` leg as a trunk's, so its route, voicemail, the pair room, recording and
//! captions are a SIP call's. Only the signalling differs: Jingle stanzas in place of SIP, and the media a str0m
//! session (`jingle_media.rs`).
//!
//! - **Two ways in** ([`Via`]): the server's federation (`moqui_core::comms::XmppLink`) for a number's JID here
//!   (`sms-jmp`), or a bridge's client session on another server (`sms-jmp-client`, plans/JMP-Chat2.md JC2:
//!   `moqui_core::comms::BridgeLink`, its stanzas handed over by [`super::bridge_jingle`]), where the call goes to the
//!   person's own JID and the bridge names the number. A leg's stanzas go back the way it came.
//! - **In.** The gateway proposes (XEP-0353 `propose`), we answer `proceed` (from the number's JID's resource `moqui`, or
//!   the session's bound JID: the call is then this server's, and the person's other apps stop ringing), and the
//!   gateway's `session-initiate` goes to `receive#PhoneCall` with `jingle` and the gateway's domain, which takes it only
//!   for a number whose calls are by its JMP bridge (`callsByEnumId` `PcbBridge`) from that bridge's gateway. The leg
//!   rings (`session-info` ringing); answering it sends `session-accept`. The service is asked off the engine's loop,
//!   for so many calls of one server at once ([`super::routing`]); one past them is told the line is busy.
//! - **Out.** A dial with `jingle` proposes to `<outside>@<gateway>` (with `jingleBridge`, on that bridge's session); the
//!   gateway's `proceed` names its full JID, which gets the `session-initiate`; its `session-accept` answers the leg. A
//!   proposal not taken up in [`super::RING_TIMEOUT`] is retracted.
//! - **Both.** `transport-info` candidates go to the session; `session-terminate` ends the leg, and a hangup here sends
//!   one; hold and resume are `session-info` (the far end hears hold music, as a trunk's caller does).
//! - The engine and the stream must be on one cluster member: the router and the bridge's session hand stanzas only to
//!   this process's engine, and a local node federating through an edge node gets no Jingle iqs (J4 refuses them).

use std::net::{IpAddr, Ipv4Addr};
use std::time::Instant;

use moqui_core::comms::JingleFrom;
use moqui_core::edge::owner::Owner;
use moqui_sip::sdp::LocalMedia;
use moqui_xmpp::jids;
use moqui_xmpp::jingle::{iq, Jingle, Jmi};
use moqui_xmpp::minidom::Element;
use moqui_xmpp::session::xml::{attr, iq_result, stanza_error, E};
use moqui_xmpp::Place;
use serde_json::Value as Json;

use super::jingle_media::JingleMedia;
use super::leg::{self, LegCommand, LegMedia};
use super::routing::SessionKey;
use super::{call_service, number, step_token, text, Command, Engine, Leg, RECEIVE_SERVICE, RING_TIMEOUT};

/// The resource of a number's JID here, which sessions are made with.
const RESOURCE: &str = "moqui";

/// Which way a Jingle leg's stanzas go.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Via {
    /// The server's federation, from the number's JID here.
    Federation,
    /// Bridge `.0`'s client session, from its bound JID.
    Bridge(String),
}

impl Via {
    pub(super) fn of(from: &JingleFrom) -> Via {
        match from {
            JingleFrom::Federation { .. } => Via::Federation,
            JingleFrom::Bridge { bridge_id, .. } => Via::Bridge(bridge_id.clone()),
        }
    }

    /// Our full JID on this way: the number's here (its bare JID `number_jid`) at [`RESOURCE`], or the bridge's
    /// session's bound JID while it is signed in.
    pub(super) fn ours(&self, number_jid: &str) -> Option<String> {
        match self {
            Via::Federation => (!number_jid.is_empty()).then(|| format!("{number_jid}/{RESOURCE}")),
            Via::Bridge(bridge) => moqui_core::comms::bridge_link(bridge).map(|link| link.bound()),
        }
    }

    /// Send `stanza` this way.
    pub(super) fn send(&self, stanza: &Element) {
        let sent = match self {
            Via::Federation => match moqui_core::comms::xmpp_link() {
                Some(link) => link.send(&String::from(stanza)),
                None => Err("XMPP federation is off".to_string()),
            },
            Via::Bridge(bridge) => match moqui_core::comms::bridge_link(bridge) {
                Some(link) => link.send(&String::from(stanza)),
                None => Err(format!("bridge {bridge}'s session is not signed in on this node")),
            },
        };
        if let Err(err) = sent {
            tracing::warn!("Jingle: a stanza did not go: {err}");
        }
    }
}

/// A Jingle leg's signalling.
pub(super) struct JingleSignal {
    pub(super) sid: String,
    /// The far end's JID: its full JID once known, the bare one an outbound proposal went to before.
    pub(super) peer: String,
    /// Our full JID: the number's here, or the bridge's session's.
    pub(super) ours: String,
    /// Which way its stanzas go.
    pub(super) via: Via,
    /// An inbound leg's answer, sent in `session-accept` when the leg is answered.
    pub(super) answer: Option<String>,
    /// An outbound leg's offer, sent in `session-initiate` once the far end proceeds.
    pub(super) offer: Option<String>,
    /// The session was set up (accepted or initiated): a hangup is a `session-terminate`, before it a JMI retract.
    pub(super) begun: bool,
}

fn next_id(prefix: &str) -> String {
    format!("{prefix}-{}", moqui_xmpp::session::xml::random_id())
}

/// A placeholder of a Jingle leg's SIP media, which it never uses.
fn no_sdp() -> LocalMedia {
    LocalMedia::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0, None)
}

impl JingleSignal {
    /// Whether session `sid` of `from`, by `via`, is this leg's: a session id is its peer's own, so a stanza of another
    /// one names another session. The peer by its bare JID, as its full one is known only from its answer.
    pub(super) fn is_of(&self, sid: &str, from: &str, via: &Via) -> bool {
        let bare = |jid: &str| jids::parse(jid).map(|jid| jid.bare());
        self.sid == sid && self.via == *via && bare(from).is_some_and(|from| bare(&self.peer) == Some(from))
    }
}

/// A free media socket, with its server-reflexive address when there is one ([`reflexive_of_port`]).
type MediaPort = (Option<std::net::UdpSocket>, Option<std::net::SocketAddr>);

/// An inbound session whose call the voice services answered ([`Engine::jingle_incoming`]).
pub(super) struct RoutedSession {
    from_way: JingleFrom,
    key: SessionKey,
    /// The session-initiate's `from` and `to`.
    from: String,
    to: String,
    from_number: String,
    to_number: String,
    offer: String,
    /// `receive#PhoneCall`'s answer, or why the call is not taken.
    answer: Result<Json, String>,
    port: MediaPort,
}

/// An outbound call with the media address it offers ([`Engine::dial_jingle`]).
pub(super) struct DialedSession {
    body: Json,
    via: Via,
    ours: String,
    pub(super) leg: String,
    port: MediaPort,
}

/// The bare JID of `jid`.
fn bare(jid: &str) -> String {
    jids::parse(jid).map(|jid| jid.bare()).unwrap_or_default()
}

impl SessionKey {
    /// Refuse the session, whose session-initiate went from `from` to `to`.
    fn refuse(&self, from: &str, to: &str, reason: &str) {
        let terminate = Jingle {
            action: "session-terminate".to_string(),
            sid: self.sid.clone(),
            reason: Some(reason.to_string()),
            ..Jingle::default()
        };
        self.via.send(&iq(&next_id("jt"), to, from, &terminate));
    }
}

/// A free media socket of `ports`, with its server-reflexive address when `sip-server@stun-server` names a STUN server
/// (the address a NAT gives it, a second candidate); none when the server does not answer in time.
async fn reflexive_of_port(ports: &super::leg::PortRange) -> MediaPort {
    let Some(socket) = ports.take() else {
        return (None, None);
    };
    let server = moqui_core::context::conf_env::setting("sip-server@stun-server");
    if server.trim().is_empty() {
        return (Some(socket), None);
    }
    let Ok(probe) = socket.try_clone() else {
        return (Some(socket), None);
    };
    let server = server.trim().to_string();
    let mapped = tokio::task::spawn_blocking(move || super::jingle_media::reflexive(&probe, &server))
        .await
        .ok()
        .flatten();
    (Some(socket), mapped)
}

/// The legs among `signals` that federation carries with a domain of `blocks`: a bridge's own session is not federation.
pub(super) fn blocked_legs(
    signals: &std::collections::HashMap<String, JingleSignal>,
    blocks: &moqui_xmpp::s2s::limits::Blocks,
) -> Vec<String> {
    signals
        .iter()
        .filter(|(_, signal)| {
            signal.via == Via::Federation
                && jids::parse(&signal.peer).is_some_and(|peer| blocks.is_blocked(&peer.domain))
        })
        .map(|(leg, _)| leg.clone())
        .collect()
}

impl Engine {
    /// A Jingle stanza (or a JMI message) for one of this server's numbers, from the federation or a bridge's session.
    /// `place` is its place in the work of what brought it, kept while a call it starts is routed.
    pub(super) fn jingle(&mut self, from: &JingleFrom, stanza: &Element, place: Place) {
        let via = Via::of(from);
        if stanza.name() == "message" {
            if let Some(jmi) = Jmi::of_message(stanza) {
                self.jingle_message(stanza, jmi, &via);
            }
            return;
        }
        if stanza.name() != "iq" || attr(stanza, "type") != "set" {
            return;
        }
        let Some(jingle) = Jingle::of_iq(stanza) else {
            via.send(&stanza_error(stanza, "cancel", "service-unavailable", None));
            return;
        };
        let leg = self.jingle_leg(&jingle.sid, &attr(stanza, "from"), &via);
        let key = SessionKey {
            sid: jingle.sid.clone(),
            peer: bare(&attr(stanza, "from")),
            via: via.clone(),
        };
        if jingle.action != "session-initiate" && leg.is_none() {
            // its call is being routed: worked once that is done
            if self.routing.keep_stanza(&key, stanza) {
                return;
            }
            let mut error = stanza_error(stanza, "cancel", "item-not-found", None);
            error.append_child(E::new("unknown-session", moqui_xmpp::jingle::ERRORS).build());
            via.send(&error);
            return;
        }
        // the iq is acknowledged at once, whatever it leads to (XEP-0166 §6)
        via.send(&iq_result(stanza).build());
        match (jingle.action.as_str(), leg) {
            ("session-initiate", None) if self.routing.is_routing(&key) => {}
            ("session-initiate", None) => self.jingle_incoming(from, stanza, &jingle, key, place),
            ("session-initiate", Some(_)) => {}
            ("session-accept", Some(leg)) => {
                let Some(sdp) = jingle.to_sdp() else { return };
                let Some(entry) = self.legs.get(&leg) else { return };
                entry.media.send(LegCommand::JingleAnswer(sdp));
                let room = entry.room.clone();
                if let Some(signal) = self.jingle.get_mut(&leg) {
                    signal.begun = true;
                    signal.peer = attr(stanza, "from");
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

    /// The leg of the session `sid` with `from`, by `via` ([`JingleSignal::is_of`]).
    fn jingle_leg(&self, sid: &str, from: &str, via: &Via) -> Option<String> {
        self.jingle
            .iter()
            .find(|(_, signal)| signal.is_of(sid, from, via))
            .map(|(leg, _)| leg.clone())
    }

    /// A JMI message: a proposal here is proceeded (its session-initiate decides); a proceed to ours gets the
    /// session-initiate; a reject or retract ends a proposal not yet a session.
    fn jingle_message(&mut self, message: &Element, jmi: Jmi, via: &Via) {
        let from = attr(message, "from");
        let to = jids::parse(&attr(message, "to"))
            .map(|to| to.bare())
            .unwrap_or_default();
        match jmi {
            Jmi::Propose { id, audio: true } => {
                let Some(ours) = via.ours(&to) else { return };
                via.send(&Jmi::Proceed { id }.message(&next_id("jmi"), &ours, &from));
            }
            Jmi::Proceed { id } => {
                let Some(leg) = self.jingle_leg(&id, &from, via) else {
                    return;
                };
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
                signal.via.send(&iq(&next_id("ji"), &signal.ours, &from, &initiate));
            }
            Jmi::Reject { id } | Jmi::Retract { id } => {
                let Some(leg) = self.jingle_leg(&id, &from, via) else {
                    return;
                };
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

    /// The gateway's session-initiate: the number's call, as a trunk's INVITE would be (`receive#PhoneCall`), asked off
    /// the engine's loop and gone on with in [`Engine::jingle_routed`].
    fn jingle_incoming(
        &mut self,
        from_way: &JingleFrom,
        iq_in: &Element,
        jingle: &Jingle,
        key: SessionKey,
        place: Place,
    ) {
        let (from, to) = (attr(iq_in, "from"), attr(iq_in, "to"));
        let (Some(caller), Some(called)) = (jids::parse(&from), jids::parse(&to)) else {
            return key.refuse(&from, &to, "failed-application");
        };
        let from_number = caller.node.unwrap_or_default();
        // the number: the JID's here, or the bridge's for its session (the person's own JID)
        let (to_number, domain) = match from_way {
            JingleFrom::Federation { domain } => (called.node.unwrap_or_default(), domain.to_lowercase()),
            JingleFrom::Bridge { number, domain, .. } => (number.clone(), domain.to_lowercase()),
        };
        let Some(offer) = jingle.to_sdp() else {
            return key.refuse(&from, &to, "unsupported-applications");
        };
        if self.stopping.load(std::sync::atomic::Ordering::Acquire) || !self.routing.begin_session(&key, &domain) {
            return key.refuse(&from, &to, "busy");
        }
        let parameters = serde_json::json!({"toNumber": to_number, "fromNumber": from_number, "instanceId": self.own,
            "jingle": true, "fromDomain": domain});
        let factory = std::sync::Arc::clone(&self.factory);
        let ports = std::sync::Arc::clone(&self.ports);
        let commands = self.commands.clone();
        let from_way = from_way.clone();
        tokio::spawn(async move {
            let answer = call_service(&factory, Owner::Own, RECEIVE_SERVICE, parameters).await;
            drop(place);
            let taken = answer
                .as_ref()
                .is_ok_and(|out| !text(out, "callSessionId").is_empty() && !text(out, "callLegId").is_empty());
            let port = if taken {
                reflexive_of_port(&ports).await
            } else {
                (None, None)
            };
            let _ = commands.send(Command::JingleRouted(Box::new(RoutedSession {
                from_way,
                key,
                from,
                to,
                from_number,
                to_number,
                offer,
                answer,
                port,
            })));
        });
    }

    /// An inbound session's call is routed: its leg rings, then the stanzas that came for it meanwhile are worked.
    pub(super) fn jingle_routed(&mut self, call: RoutedSession) {
        let waited = self.routing.end_session(&call.key);
        let from_way = call.from_way.clone();
        self.jingle_ring(call, waited.blocked);
        for stanza in waited.stanzas {
            self.jingle(&from_way, &stanza, Place::default());
        }
    }

    /// Ring an inbound session's call, or refuse it.
    fn jingle_ring(&mut self, call: RoutedSession, blocked: bool) {
        let RoutedSession {
            from_way: _,
            key,
            from,
            to,
            from_number,
            to_number,
            offer,
            answer,
            port: reflexive,
        } = call;
        let refuse = |reason: &str| key.refuse(&from, &to, reason);
        let out = match answer {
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
        if blocked || self.stopping.load(std::sync::atomic::Ordering::Acquire) {
            let why = if blocked {
                "the far end's server is blocked"
            } else {
                "the SIP engine stopped"
            };
            self.note_leg(&room, &leg, "ended", None, why);
            return refuse("decline");
        }
        let (called, via) = (jids::parse(&to), key.via.clone());
        let started = (|| {
            let socket = reflexive.0.ok_or("no free port in sip-server@rtp-ports")?;
            let candidate = leg::sdp_address(self.public, &socket).ok_or("the media socket has no address")?;
            let local = socket.local_addr().map_err(|err| err.to_string())?;
            let (media, answer) = JingleMedia::answer(&offer, candidate, reflexive.1, local, Instant::now())?;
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
        let ours = if called.is_some_and(|called| called.resource.is_some()) {
            to.clone()
        } else {
            via.ours(&bare(&to))
                .unwrap_or_else(|| format!("{}/{RESOURCE}", bare(&to)))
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
                sid: key.sid.clone(),
                peer: from.clone(),
                ours: ours.clone(),
                via: via.clone(),
                answer: Some(answer),
                offer: None,
                begun: false,
            },
        );
        let ringing = Jingle {
            action: "session-info".to_string(),
            sid: key.sid.clone(),
            info: Some("ringing".to_string()),
            ..Jingle::default()
        };
        via.send(&iq(&next_id("jr"), &ours, &from, &ringing));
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
        signal
            .via
            .send(&iq(&next_id("ja"), &signal.ours, &signal.peer, &accept));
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
            signal
                .via
                .send(&iq(&next_id("jt"), &signal.ours, &signal.peer, &terminate));
        } else if signal.offer.is_some() {
            signal
                .via
                .send(&Jmi::Retract { id: signal.sid }.message(&next_id("jmi"), &signal.ours, &signal.peer));
        } else {
            // an inbound call refused before it was answered
            let terminate = Jingle {
                action: "session-terminate".to_string(),
                sid: signal.sid,
                reason: Some("decline".to_string()),
                ..Jingle::default()
            };
            signal
                .via
                .send(&iq(&next_id("jt"), &signal.ours, &signal.peer, &terminate));
        }
        true
    }

    /// End the legs that federation carries with a domain of `blocks`.
    pub(super) fn jingle_blocked(&mut self, blocks: &moqui_xmpp::s2s::limits::Blocks) {
        self.routing.block(blocks);
        for leg in blocked_legs(&self.jingle, blocks) {
            // its server gets no session-terminate, as nothing goes to it any more; the leg's media ends here
            self.jingle.remove(&leg);
            self.voicemail.remove(&leg);
            self.forget_ivr(&leg);
            self.ring_timers.clear(&leg);
            if let Some(entry) = self.legs.remove(&leg) {
                self.note_leg(&entry.room, &leg, "ended", None, "the far end's server is blocked");
            }
        }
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
            signal.via.send(&iq(&next_id("jh"), &signal.ours, &signal.peer, &info));
        }
        true
    }

    /// An outbound proposal's ring timeout: still not taken up, it is retracted and the leg ends unanswered.
    pub(super) fn jingle_ring_timeout(&mut self, leg: &str) {
        if !self.jingle.get(leg).is_some_and(|signal| !signal.begun) {
            return;
        }
        self.jingle_hangup(leg);
        if let Some(entry) = self.legs.remove(leg) {
            self.note_leg(&entry.room, leg, "canceled", None, "not answered in time");
        }
    }

    /// A dial through the number's JMP bridge (`jingle`): proposed to `jingleTo` (`<outside>@<gateway>`) from
    /// `jingleFrom` (the number's JID), or on bridge `jingleBridge`'s client session, the leg's media offered at once.
    /// Those are this server's own, so only its own calls dial this way: a paired node's numbers call by its trunks. The
    /// call and the number are checked as a trunk dial's are, and no emergency call goes this way. The media's address is
    /// asked for off the engine's loop, and the call goes on in [`Engine::jingle_dialed`].
    pub(super) fn dial_jingle(&mut self, body: &Json) {
        let room = text(body, "callSessionId");
        let leg = text(body, "callLegId");
        if super::owners::owner_of(&room) != Owner::Own {
            tracing::warn!("Jingle call {leg} refused: a paired node's call has no JMP number here");
            self.note_leg(
                &room,
                &leg,
                "failed",
                Some(403),
                "the number's JMP account is not on this node",
            );
            return;
        }
        if self.dial_is_over(&room, &leg) {
            return;
        }
        if let Err(why) = super::dial_target(body, false, &self.policy) {
            tracing::warn!("Jingle call {leg} refused: {why}");
            self.note_leg(&room, &leg, "failed", Some(403), why);
            return;
        }
        let peer = text(body, "jingleTo");
        let bridge = text(body, "jingleBridge");
        let via = if bridge.is_empty() {
            Via::Federation
        } else {
            Via::Bridge(bridge)
        };
        let Some(ours) = via.ours(&text(body, "jingleFrom")).filter(|_| !peer.is_empty()) else {
            let why = if via == Via::Federation {
                "a Jingle dial names its JIDs"
            } else {
                "the number's JMP account is not signed in on this node"
            };
            self.note_leg(&room, &leg, "failed", Some(403), why);
            return;
        };
        if self.max_concurrent > 0 && self.legs.len() + self.routing.dials() >= self.max_concurrent {
            self.note_leg(&room, &leg, "failed", Some(403), "tooManyCalls");
            return;
        }
        self.routing.begin_dial(&leg);
        let ports = std::sync::Arc::clone(&self.ports);
        let commands = self.commands.clone();
        let body = body.clone();
        tokio::spawn(async move {
            let port = reflexive_of_port(&ports).await;
            let _ = commands.send(Command::JingleDialed(Box::new(DialedSession {
                body,
                via,
                ours,
                leg,
                port,
            })));
        });
    }

    /// An outbound call has its media address: offered, and proposed to the far end.
    pub(super) fn jingle_dialed(&mut self, dialed: DialedSession) {
        let DialedSession {
            body,
            via,
            ours,
            leg,
            port: reflexive,
        } = dialed;
        self.routing.end_dial(&leg);
        let room = text(&body, "callSessionId");
        let peer = text(&body, "jingleTo");
        // asked again, as the engine may stop or the call be given up while the address was asked for
        if self.dial_is_over(&room, &leg) {
            return;
        }
        let started = (|| {
            let socket = reflexive.0.ok_or("no free port in sip-server@rtp-ports")?;
            let candidate = leg::sdp_address(self.public, &socket).ok_or("the media socket has no address")?;
            let local = socket.local_addr().map_err(|err| err.to_string())?;
            let (media, offer) = JingleMedia::offer(candidate, reflexive.1, local, Instant::now())?;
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
        self.legs.insert(
            leg.clone(),
            Leg {
                room,
                media,
                local: no_sdp(),
                caller: String::new(),
                dialed: text(&body, "toNumber"),
                answered: true,
                device: None,
                srtp_local: None,
                sip_answered: true,
                held: false,
            },
        );
        self.jingle.insert(
            leg.clone(),
            JingleSignal {
                sid: sid.clone(),
                peer: peer.clone(),
                ours: ours.clone(),
                via: via.clone(),
                answer: None,
                offer: Some(offer),
                begun: false,
            },
        );
        via.send(&Jmi::Propose { id: sid, audio: true }.message(&next_id("jmi"), &ours, &peer));
        // not taken up in time: retracted
        let commands = self.commands.clone();
        tokio::spawn(async move {
            tokio::time::sleep(RING_TIMEOUT).await;
            let _ = commands.send(Command::JingleRingTimeout { leg });
        });
    }
}
