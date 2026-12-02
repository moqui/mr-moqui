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

//! Jingle audio sessions (plans/archive/JMP-Chat.md J5): the session (XEP-0166) with RTP audio (XEP-0167), ICE-UDP (XEP-0176)
//! and DTLS-SRTP (XEP-0320), as Conversations, Dino and Cheogram send them, mapped to and from the SDP of a WebRTC
//! stack (XEP-0167 §7, XEP-0176 §5, XEP-0320, XEP-0293 feedback, XEP-0294 header extensions, XEP-0338 BUNDLE), and
//! call setup by Jingle Message Initiation (XEP-0353). No I/O: the host's SIP engine sends and takes the stanzas.
//!
//! The SDP made here is one bundled audio section, as str0m reads it; what it cannot carry (video, a second content,
//! a data channel) is left out.

use minidom::Element;

use crate::session::xml::{attr, E};

/// Jingle (XEP-0166).
pub const NS: &str = "urn:xmpp:jingle:1";
/// RTP sessions (XEP-0167).
pub const RTP: &str = "urn:xmpp:jingle:apps:rtp:1";
/// RTP session info: ringing, hold, active, mute (XEP-0167 §7).
pub const RTP_INFO: &str = "urn:xmpp:jingle:apps:rtp:info:1";
/// ICE-UDP transport (XEP-0176).
pub const ICE_UDP: &str = "urn:xmpp:jingle:transports:ice-udp:1";
/// DTLS-SRTP fingerprints (XEP-0320).
pub const DTLS: &str = "urn:xmpp:jingle:apps:dtls:0";
/// RTCP feedback (XEP-0293).
pub const RTCP_FB: &str = "urn:xmpp:jingle:apps:rtp:rtcp-fb:0";
/// RTP header extensions (XEP-0294).
pub const HDREXT: &str = "urn:xmpp:jingle:apps:rtp:rtp-hdrext:0";
/// Content grouping: BUNDLE (XEP-0338).
pub const GROUPING: &str = "urn:xmpp:jingle:apps:grouping:0";
/// Jingle errors (XEP-0166 §10).
pub const ERRORS: &str = "urn:xmpp:jingle:errors:1";
/// Jingle Message Initiation (XEP-0353).
pub const JMI: &str = "urn:xmpp:jingle-message:0";

/// A payload type of an RTP description.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Payload {
    pub id: u8,
    pub name: String,
    pub clockrate: u32,
    pub channels: u8,
    /// Its format parameters (`a=fmtp`), in order.
    pub parameters: Vec<(String, String)>,
    /// Its RTCP feedback (`a=rtcp-fb`): type and subtype.
    pub feedback: Vec<(String, String)>,
}

/// An RTP description (XEP-0167).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rtp {
    pub media: String,
    pub payloads: Vec<Payload>,
    pub rtcp_mux: bool,
    /// Header extensions: id and URI.
    pub hdrexts: Vec<(u16, String)>,
}

/// A DTLS fingerprint (XEP-0320).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fingerprint {
    pub hash: String,
    /// `actpass`, `active` or `passive`.
    pub setup: String,
    pub value: String,
}

/// An ICE candidate (XEP-0176).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Candidate {
    pub component: u8,
    pub foundation: String,
    pub generation: u32,
    pub id: String,
    pub ip: String,
    pub port: u16,
    pub priority: u32,
    pub protocol: String,
    /// `host`, `srflx`, `prflx` or `relay`.
    pub kind: String,
    pub rel_addr: Option<String>,
    pub rel_port: Option<u16>,
}

impl Candidate {
    /// The candidate as an SDP attribute value (`candidate:...`, without `a=`).
    pub fn to_sdp(&self) -> String {
        let mut line = format!(
            "candidate:{} {} {} {} {} {} typ {}",
            self.foundation,
            self.component.max(1),
            self.protocol.to_lowercase(),
            self.priority,
            self.ip,
            self.port,
            self.kind
        );
        if let (Some(addr), Some(port)) = (&self.rel_addr, self.rel_port) {
            line.push_str(&format!(" raddr {addr} rport {port}"));
        }
        line.push_str(&format!(" generation {}", self.generation));
        line
    }

    /// A candidate from an SDP attribute value (`candidate:...`, with or without `a=`); `id` names it.
    pub fn from_sdp(line: &str, id: &str) -> Option<Candidate> {
        let line = line.trim().trim_start_matches("a=").strip_prefix("candidate:")?;
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 8 || parts[6] != "typ" {
            return None;
        }
        let mut candidate = Candidate {
            foundation: parts[0].to_string(),
            component: parts[1].parse().ok()?,
            protocol: parts[2].to_lowercase(),
            priority: parts[3].parse().ok()?,
            ip: parts[4].to_string(),
            port: parts[5].parse().ok()?,
            kind: parts[7].to_string(),
            id: id.to_string(),
            ..Candidate::default()
        };
        let mut rest = parts[8..].iter();
        while let (Some(key), Some(value)) = (rest.next(), rest.next()) {
            match *key {
                "raddr" => candidate.rel_addr = Some((*value).to_string()),
                "rport" => candidate.rel_port = value.parse().ok(),
                "generation" => candidate.generation = value.parse().unwrap_or(0),
                _ => {}
            }
        }
        Some(candidate)
    }
}

/// An ICE-UDP transport (XEP-0176), with its DTLS fingerprint.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IceUdp {
    pub ufrag: String,
    pub pwd: String,
    pub fingerprint: Option<Fingerprint>,
    pub candidates: Vec<Candidate>,
}

/// A content: an RTP description and its transport.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Content {
    pub creator: String,
    pub name: String,
    /// `both`, `initiator`, `responder` or `none`.
    pub senders: String,
    pub rtp: Option<Rtp>,
    pub transport: Option<IceUdp>,
}

/// A `<jingle/>` element.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Jingle {
    pub action: String,
    pub sid: String,
    pub initiator: String,
    pub responder: String,
    pub contents: Vec<Content>,
    /// A session-terminate's reason (`success`, `busy`, `decline`, ...).
    pub reason: Option<String>,
    /// A session-info's payload (`ringing`, `hold`, `active`, `mute`, `unmute`).
    pub info: Option<String>,
    /// Content names bundled together (XEP-0338).
    pub bundle: Vec<String>,
}

impl Jingle {
    /// The `<jingle/>` of an iq, if it has one.
    pub fn of_iq(iq: &Element) -> Option<Jingle> {
        iq.get_child("jingle", NS).map(Jingle::parse)
    }

    /// Read a `<jingle/>` element.
    pub fn parse(jingle: &Element) -> Jingle {
        let contents = jingle
            .children()
            .filter(|child| child.is("content", NS))
            .map(|content| Content {
                creator: attr(content, "creator"),
                name: attr(content, "name"),
                senders: match attr(content, "senders") {
                    senders if senders.is_empty() => "both".to_string(),
                    senders => senders,
                },
                rtp: content.get_child("description", RTP).map(parse_rtp),
                transport: content.get_child("transport", ICE_UDP).map(parse_transport),
            })
            .collect();
        let reason = jingle.get_child("reason", NS).and_then(|reason| {
            reason
                .children()
                .find(|child| child.name() != "text")
                .map(|condition| condition.name().to_string())
        });
        let info = jingle
            .children()
            .find(|child| child.ns() == RTP_INFO)
            .map(|info| info.name().to_string());
        let bundle = jingle
            .children()
            .find(|child| child.is("group", GROUPING) && attr(child, "semantics") == "BUNDLE")
            .map(|group| group.children().map(|content| attr(content, "name")).collect())
            .unwrap_or_default();
        Jingle {
            action: attr(jingle, "action"),
            sid: attr(jingle, "sid"),
            initiator: attr(jingle, "initiator"),
            responder: attr(jingle, "responder"),
            contents,
            reason,
            info,
            bundle,
        }
    }

    /// The `<jingle/>` element.
    pub fn build(&self) -> Element {
        let mut jingle = E::new("jingle", NS)
            .a("action", self.action.clone())
            .a("sid", self.sid.clone());
        if !self.initiator.is_empty() {
            jingle = jingle.a("initiator", self.initiator.clone());
        }
        if !self.responder.is_empty() {
            jingle = jingle.a("responder", self.responder.clone());
        }
        for content in &self.contents {
            let mut el = E::new("content", NS)
                .a("creator", content.creator.clone())
                .a("name", content.name.clone());
            if !content.senders.is_empty() && content.senders != "both" {
                el = el.a("senders", content.senders.clone());
            }
            if let Some(rtp) = &content.rtp {
                el = el.c(build_rtp(rtp));
            }
            if let Some(transport) = &content.transport {
                el = el.c(build_transport(transport));
            }
            jingle = jingle.c(el);
        }
        if !self.bundle.is_empty() {
            let mut group = E::new("group", GROUPING).a("semantics", "BUNDLE");
            for name in &self.bundle {
                group = group.c(E::new("content", GROUPING).a("name", name.clone()));
            }
            jingle = jingle.c(group);
        }
        if let Some(reason) = &self.reason {
            jingle = jingle.c(E::new("reason", NS).c(E::new(reason, NS)));
        }
        if let Some(info) = &self.info {
            jingle = jingle.c(E::new(info, RTP_INFO));
        }
        jingle.build()
    }

    /// The audio content, if there is one.
    pub fn audio(&self) -> Option<&Content> {
        self.contents
            .iter()
            .find(|content| content.rtp.as_ref().is_some_and(|rtp| rtp.media == "audio"))
    }

    /// The session's audio as one bundled SDP section (an offer of a session-initiate, an answer of a session-accept):
    /// `None` when it has no audio with a transport.
    pub fn to_sdp(&self) -> Option<String> {
        let content = self.audio()?;
        let rtp = content.rtp.as_ref()?;
        let transport = content.transport.as_ref()?;
        let mid = if content.name.is_empty() { "0" } else { &content.name };
        let ids: Vec<String> = rtp.payloads.iter().map(|payload| payload.id.to_string()).collect();
        let mut sdp = String::new();
        let line = |sdp: &mut String, text: &str| {
            sdp.push_str(text);
            sdp.push_str("\r\n");
        };
        let session_id: u64 = self
            .sid
            .bytes()
            .fold(0_u64, |hash, byte| hash.wrapping_mul(31).wrapping_add(u64::from(byte)))
            & 0x7fff_ffff_ffff;
        line(&mut sdp, "v=0");
        line(&mut sdp, &format!("o=- {session_id} 2 IN IP4 0.0.0.0"));
        line(&mut sdp, "s=-");
        line(&mut sdp, "t=0 0");
        line(&mut sdp, &format!("a=group:BUNDLE {mid}"));
        line(&mut sdp, &format!("m=audio 9 UDP/TLS/RTP/SAVPF {}", ids.join(" ")));
        line(&mut sdp, "c=IN IP4 0.0.0.0");
        line(&mut sdp, &format!("a=mid:{mid}"));
        line(
            &mut sdp,
            &format!("a={}", direction_of(&content.senders, &content.creator, self)),
        );
        line(&mut sdp, "a=rtcp-mux");
        line(&mut sdp, &format!("a=ice-ufrag:{}", transport.ufrag));
        line(&mut sdp, &format!("a=ice-pwd:{}", transport.pwd));
        if let Some(fingerprint) = &transport.fingerprint {
            line(
                &mut sdp,
                &format!("a=fingerprint:{} {}", fingerprint.hash, fingerprint.value),
            );
            line(
                &mut sdp,
                &format!(
                    "a=setup:{}",
                    if fingerprint.setup.is_empty() {
                        "actpass"
                    } else {
                        &fingerprint.setup
                    }
                ),
            );
        }
        for (id, uri) in &rtp.hdrexts {
            line(&mut sdp, &format!("a=extmap:{id} {uri}"));
        }
        for payload in &rtp.payloads {
            let channels = if payload.channels > 1 {
                format!("/{}", payload.channels)
            } else {
                String::new()
            };
            line(
                &mut sdp,
                &format!(
                    "a=rtpmap:{} {}/{}{channels}",
                    payload.id, payload.name, payload.clockrate
                ),
            );
            if !payload.parameters.is_empty() {
                let parameters: Vec<String> = payload
                    .parameters
                    .iter()
                    .map(|(name, value)| {
                        if name.is_empty() {
                            value.clone()
                        } else {
                            format!("{name}={value}")
                        }
                    })
                    .collect();
                line(&mut sdp, &format!("a=fmtp:{} {}", payload.id, parameters.join(";")));
            }
            for (kind, subtype) in &payload.feedback {
                let feedback = if subtype.is_empty() {
                    kind.clone()
                } else {
                    format!("{kind} {subtype}")
                };
                line(&mut sdp, &format!("a=rtcp-fb:{} {feedback}", payload.id));
            }
        }
        for candidate in &transport.candidates {
            line(&mut sdp, &format!("a={}", candidate.to_sdp()));
        }
        Some(sdp)
    }

    /// A session of `action` and `sid` whose audio content (created by `creator`, named by the SDP's `a=mid`) is the
    /// SDP's one audio section: a session-initiate from an offer, a session-accept from an answer.
    pub fn from_sdp(sdp: &str, action: &str, sid: &str, creator: &str) -> Option<Jingle> {
        let mut rtp = Rtp {
            media: "audio".to_string(),
            ..Rtp::default()
        };
        let mut transport = IceUdp::default();
        let mut fingerprint: Option<(String, String)> = None;
        let mut setup = String::new();
        let mut mid = String::new();
        let mut senders = "both".to_string();
        let mut in_audio = false;
        let mut seen_audio = false;
        let mut session_fingerprint: Option<(String, String)> = None;
        let mut session_setup = String::new();
        for raw in sdp.lines() {
            let line = raw.trim();
            if let Some(media) = line.strip_prefix("m=") {
                in_audio = media.starts_with("audio ") && !seen_audio;
                if in_audio {
                    seen_audio = true;
                    for id in media.split_whitespace().skip(3) {
                        if let Ok(id) = id.parse::<u8>() {
                            rtp.payloads.push(Payload {
                                id,
                                ..Payload::default()
                            });
                        }
                    }
                }
                continue;
            }
            let Some(attribute) = line.strip_prefix("a=") else {
                continue;
            };
            let (name, value) = attribute.split_once(':').unwrap_or((attribute, ""));
            // session-level fingerprint and setup apply to the media sections that name none
            if !seen_audio {
                match name {
                    "fingerprint" => {
                        session_fingerprint = value.split_once(' ').map(|(h, v)| (h.to_string(), v.to_string()))
                    }
                    "setup" => session_setup = value.to_string(),
                    _ => {}
                }
                continue;
            }
            if !in_audio {
                continue;
            }
            match name {
                "mid" => mid = value.to_string(),
                "sendrecv" | "sendonly" | "recvonly" | "inactive" => senders = senders_of(name, creator),
                "rtcp-mux" => rtp.rtcp_mux = true,
                "ice-ufrag" => transport.ufrag = value.to_string(),
                "ice-pwd" => transport.pwd = value.to_string(),
                "fingerprint" => fingerprint = value.split_once(' ').map(|(h, v)| (h.to_string(), v.to_string())),
                "setup" => setup = value.to_string(),
                "extmap" => {
                    if let Some((id, uri)) = value.split_once(' ') {
                        if let Ok(id) = id.split('/').next().unwrap_or(id).parse::<u16>() {
                            rtp.hdrexts
                                .push((id, uri.split_whitespace().next().unwrap_or(uri).to_string()));
                        }
                    }
                }
                "rtpmap" => {
                    let Some((id, codec)) = value.split_once(' ') else {
                        continue;
                    };
                    let Ok(id) = id.parse::<u8>() else { continue };
                    let mut parts = codec.split('/');
                    if let Some(payload) = rtp.payloads.iter_mut().find(|payload| payload.id == id) {
                        payload.name = parts.next().unwrap_or("").to_string();
                        payload.clockrate = parts.next().and_then(|rate| rate.parse().ok()).unwrap_or(0);
                        payload.channels = parts.next().and_then(|channels| channels.parse().ok()).unwrap_or(1);
                    }
                }
                "fmtp" => {
                    let Some((id, parameters)) = value.split_once(' ') else {
                        continue;
                    };
                    let Ok(id) = id.parse::<u8>() else { continue };
                    if let Some(payload) = rtp.payloads.iter_mut().find(|payload| payload.id == id) {
                        payload.parameters = parameters
                            .split(';')
                            .map(str::trim)
                            .filter(|parameter| !parameter.is_empty())
                            .map(|parameter| match parameter.split_once('=') {
                                Some((name, value)) => (name.trim().to_string(), value.trim().to_string()),
                                None => (String::new(), parameter.to_string()),
                            })
                            .collect();
                    }
                }
                "rtcp-fb" => {
                    let Some((id, feedback)) = value.split_once(' ') else {
                        continue;
                    };
                    let Ok(id) = id.parse::<u8>() else { continue };
                    let (kind, subtype) = feedback.split_once(' ').unwrap_or((feedback, ""));
                    if let Some(payload) = rtp.payloads.iter_mut().find(|payload| payload.id == id) {
                        payload.feedback.push((kind.to_string(), subtype.to_string()));
                    }
                }
                "candidate" => {
                    let id = format!("c{}", transport.candidates.len() + 1);
                    if let Some(candidate) = Candidate::from_sdp(&format!("candidate:{value}"), &id) {
                        transport.candidates.push(candidate);
                    }
                }
                _ => {}
            }
        }
        if !seen_audio {
            return None;
        }
        // payloads the SDP named but did not map (a static type with no rtpmap) keep only what the id says
        for payload in &mut rtp.payloads {
            if payload.name.is_empty() {
                (payload.name, payload.clockrate) = match payload.id {
                    0 => ("PCMU".to_string(), 8000),
                    8 => ("PCMA".to_string(), 8000),
                    9 => ("G722".to_string(), 8000),
                    _ => (String::new(), 0),
                };
                payload.channels = 1;
            }
        }
        rtp.payloads.retain(|payload| !payload.name.is_empty());
        let fingerprint = fingerprint.or(session_fingerprint);
        if setup.is_empty() {
            setup = session_setup;
        }
        transport.fingerprint = fingerprint.map(|(hash, value)| Fingerprint {
            hash,
            setup: if setup.is_empty() { "actpass".to_string() } else { setup },
            value,
        });
        let name = if mid.is_empty() { "0".to_string() } else { mid };
        Some(Jingle {
            action: action.to_string(),
            sid: sid.to_string(),
            contents: vec![Content {
                creator: creator.to_string(),
                name: name.clone(),
                senders,
                rtp: Some(rtp),
                transport: Some(transport),
            }],
            bundle: vec![name],
            ..Jingle::default()
        })
    }
}

/// The SDP direction of a content's `senders`, from the side of the party that made this SDP: the initiator of a
/// session-initiate, the responder of a session-accept.
fn direction_of(senders: &str, _creator: &str, jingle: &Jingle) -> &'static str {
    let offering = jingle.action == "session-initiate" || jingle.action == "content-add";
    match (senders, offering) {
        ("none", _) => "inactive",
        ("initiator", true) | ("responder", false) => "sendonly",
        ("initiator", false) | ("responder", true) => "recvonly",
        _ => "sendrecv",
    }
}

/// The `senders` of an SDP direction, the SDP's maker being the content's `creator` (the initiator).
fn senders_of(direction: &str, creator: &str) -> String {
    let maker_is_initiator = creator != "responder";
    match (direction, maker_is_initiator) {
        ("inactive", _) => "none",
        ("sendonly", true) | ("recvonly", false) => "initiator",
        ("sendonly", false) | ("recvonly", true) => "responder",
        _ => "both",
    }
    .to_string()
}

fn parse_rtp(description: &Element) -> Rtp {
    Rtp {
        media: attr(description, "media"),
        payloads: description
            .children()
            .filter(|child| child.is("payload-type", RTP))
            .map(|payload| Payload {
                id: attr(payload, "id").parse().unwrap_or(0),
                name: attr(payload, "name"),
                clockrate: attr(payload, "clockrate").parse().unwrap_or(0),
                channels: attr(payload, "channels").parse().unwrap_or(1),
                parameters: payload
                    .children()
                    .filter(|child| child.is("parameter", RTP))
                    .map(|parameter| (attr(parameter, "name"), attr(parameter, "value")))
                    .collect(),
                feedback: payload
                    .children()
                    .filter(|child| child.is("rtcp-fb", RTCP_FB))
                    .map(|feedback| (attr(feedback, "type"), attr(feedback, "subtype")))
                    .collect(),
            })
            .collect(),
        rtcp_mux: description.has_child("rtcp-mux", RTP),
        hdrexts: description
            .children()
            .filter(|child| child.is("rtp-hdrext", HDREXT))
            .filter_map(|ext| Some((attr(ext, "id").parse().ok()?, attr(ext, "uri"))))
            .collect(),
    }
}

fn build_rtp(rtp: &Rtp) -> Element {
    let mut description = E::new("description", RTP).a("media", rtp.media.clone());
    for payload in &rtp.payloads {
        let mut el = E::new("payload-type", RTP)
            .a("id", payload.id.to_string())
            .a("name", payload.name.clone())
            .a("clockrate", payload.clockrate.to_string());
        if payload.channels > 1 {
            el = el.a("channels", payload.channels.to_string());
        }
        for (name, value) in &payload.parameters {
            el = el.c(E::new("parameter", RTP)
                .a("name", name.clone())
                .a("value", value.clone()));
        }
        for (kind, subtype) in &payload.feedback {
            let mut feedback = E::new("rtcp-fb", RTCP_FB).a("type", kind.clone());
            if !subtype.is_empty() {
                feedback = feedback.a("subtype", subtype.clone());
            }
            el = el.c(feedback);
        }
        description = description.c(el);
    }
    for (id, uri) in &rtp.hdrexts {
        description = description.c(E::new("rtp-hdrext", HDREXT)
            .a("id", id.to_string())
            .a("uri", uri.clone()));
    }
    if rtp.rtcp_mux {
        description = description.c(E::new("rtcp-mux", RTP));
    }
    description.build()
}

fn parse_transport(transport: &Element) -> IceUdp {
    IceUdp {
        ufrag: attr(transport, "ufrag"),
        pwd: attr(transport, "pwd"),
        fingerprint: transport.get_child("fingerprint", DTLS).map(|fingerprint| Fingerprint {
            hash: attr(fingerprint, "hash"),
            setup: attr(fingerprint, "setup"),
            value: fingerprint.text().trim().to_string(),
        }),
        candidates: transport
            .children()
            .filter(|child| child.is("candidate", ICE_UDP))
            .map(|candidate| Candidate {
                component: attr(candidate, "component").parse().unwrap_or(1),
                foundation: attr(candidate, "foundation"),
                generation: attr(candidate, "generation").parse().unwrap_or(0),
                id: attr(candidate, "id"),
                ip: attr(candidate, "ip"),
                port: attr(candidate, "port").parse().unwrap_or(0),
                priority: attr(candidate, "priority").parse().unwrap_or(0),
                protocol: attr(candidate, "protocol"),
                kind: match attr(candidate, "type") {
                    kind if kind.is_empty() => "host".to_string(),
                    kind => kind,
                },
                rel_addr: Some(attr(candidate, "rel-addr")).filter(|addr| !addr.is_empty()),
                rel_port: attr(candidate, "rel-port").parse().ok(),
            })
            .collect(),
    }
}

fn build_transport(transport: &IceUdp) -> Element {
    let mut el = E::new("transport", ICE_UDP);
    if !transport.ufrag.is_empty() {
        el = el.a("ufrag", transport.ufrag.clone()).a("pwd", transport.pwd.clone());
    }
    if let Some(fingerprint) = &transport.fingerprint {
        el = el.c(E::new("fingerprint", DTLS)
            .a("hash", fingerprint.hash.clone())
            .a("setup", fingerprint.setup.clone())
            .t(fingerprint.value.clone()));
    }
    for candidate in &transport.candidates {
        let mut c = E::new("candidate", ICE_UDP)
            .a("component", candidate.component.to_string())
            .a("foundation", candidate.foundation.clone())
            .a("generation", candidate.generation.to_string())
            .a("id", candidate.id.clone())
            .a("ip", candidate.ip.clone())
            .a("network", "0")
            .a("port", candidate.port.to_string())
            .a("priority", candidate.priority.to_string())
            .a("protocol", candidate.protocol.clone())
            .a("type", candidate.kind.clone());
        if let (Some(addr), Some(port)) = (&candidate.rel_addr, candidate.rel_port) {
            c = c.a("rel-addr", addr.clone()).a("rel-port", port.to_string());
        }
        el = el.c(c);
    }
    el.build()
}

/// A Jingle Message Initiation (XEP-0353) in a message: its action and its session id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Jmi {
    /// A call is offered (with audio when `audio`).
    Propose {
        id: String,
        audio: bool,
    },
    Retract {
        id: String,
    },
    Accept {
        id: String,
    },
    Reject {
        id: String,
    },
    /// The callee will take the session: the caller sends session-initiate to the full JID that said so.
    Proceed {
        id: String,
    },
    Finish {
        id: String,
        reason: Option<String>,
    },
}

impl Jmi {
    /// The JMI of a message, if it carries one.
    pub fn of_message(message: &Element) -> Option<Jmi> {
        let el = message.children().find(|child| child.ns() == JMI)?;
        let id = attr(el, "id");
        if id.is_empty() {
            return None;
        }
        Some(match el.name() {
            "propose" => Jmi::Propose {
                id,
                audio: el
                    .children()
                    .any(|child| child.is("description", RTP) && attr(child, "media") == "audio"),
            },
            "retract" => Jmi::Retract { id },
            "accept" => Jmi::Accept { id },
            "reject" => Jmi::Reject { id },
            "proceed" => Jmi::Proceed { id },
            "finish" => Jmi::Finish {
                id,
                reason: el.get_child("reason", NS).and_then(|reason| {
                    reason
                        .children()
                        .find(|child| child.name() != "text")
                        .map(|condition| condition.name().to_string())
                }),
            },
            _ => return None,
        })
    }

    pub fn id(&self) -> &str {
        match self {
            Jmi::Propose { id, .. }
            | Jmi::Retract { id }
            | Jmi::Accept { id }
            | Jmi::Reject { id }
            | Jmi::Proceed { id }
            | Jmi::Finish { id, .. } => id,
        }
    }

    /// The message carrying it, from `from` to `to`, its id `message_id`; a store hint, so it is archived and carbon
    /// copied as XEP-0353 asks.
    pub fn message(&self, message_id: &str, from: &str, to: &str) -> Element {
        let (name, extra): (&str, Option<Element>) = match self {
            Jmi::Propose { audio, .. } => (
                "propose",
                audio.then(|| E::new("description", RTP).a("media", "audio").build()),
            ),
            Jmi::Retract { .. } => ("retract", None),
            Jmi::Accept { .. } => ("accept", None),
            Jmi::Reject { .. } => ("reject", None),
            Jmi::Proceed { .. } => ("proceed", None),
            Jmi::Finish { reason, .. } => (
                "finish",
                reason
                    .as_ref()
                    .map(|reason| E::new("reason", NS).c(E::new(reason, NS)).build()),
            ),
        };
        let mut el = E::new(name, JMI).a("id", self.id().to_string());
        if let Some(extra) = extra {
            el = el.c(extra);
        }
        E::new("message", crate::ns::CLIENT)
            .a("type", "chat")
            .a("id", message_id.to_string())
            .a("from", from.to_string())
            .a("to", to.to_string())
            .c(el)
            .c(E::new("store", "urn:xmpp:hints"))
            .build()
    }
}

/// An iq `set` carrying `jingle`, from `from` to `to`.
pub fn iq(id: &str, from: &str, to: &str, jingle: &Jingle) -> Element {
    E::new("iq", crate::ns::CLIENT)
        .a("type", "set")
        .a("id", id.to_string())
        .a("from", from.to_string())
        .a("to", to.to_string())
        .c(jingle.build())
        .build()
}

/// Whether `stanza` is a call's: a Jingle iq, or a JMI (XEP-0353) message.
pub fn is_jingle(stanza: &Element) -> bool {
    match stanza.name() {
        "iq" => stanza.has_child("jingle", NS),
        "message" => stanza.children().any(|child| child.ns() == JMI),
        _ => false,
    }
}

#[cfg(test)]
#[path = "jingle_tests.rs"]
mod tests;
