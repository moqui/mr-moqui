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

//! Jingle calls of a JMP number (plans/archive/JMP-Chat.md J5) on a real server: XMPP federation, the SIP engine and call media,
//! with john's JMP number `+15550100003` whose calls are by its bridge, the bridge's gateway a fake Cheogram,
//! `b.example`: a remote server of `moqui_xmpp::s2s` (as in `xmpp_s2s.rs`) with a str0m full ICE agent for its media.
//!
//! In: the gateway proposes (XEP-0353) and gets `proceed`, its `session-initiate` is acknowledged and rings john
//! (`session-info` ringing); he answers, the gateway gets `session-accept`, ICE and DTLS connect, and his browser hears
//! the caller and the caller the call. The gateway's `session-terminate` ends the call. Out: john calls an outside
//! number from it, the gateway gets the proposal, proceeds, takes the `session-initiate`, accepts, and audio goes
//! each way. The stanzas are hand-made to the documented forms until JMP-Chat2 JC3 captures Cheogram's.
//!
//! A JID elsewhere (plans/JMP-Chat2.md JC2): the same number's calls on its `sms-jmp-client` bridge's session, here a
//! recording `BridgeLink` in its place: the gateway's stanzas handed over as the session hands them
//! (`moqui_core::comms::jingle_to_engine`), and the engine's answers, from the session's bound JID, on the link.

#![cfg(all(
    unix,
    feature = "embedded-postgres",
    feature = "xmpp",
    feature = "sip",
    feature = "channels"
))]

use std::net::{SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use moqui_lib::object::{to_plain_string, Value};
use moqui_rtc::audio::opus::OpusEncoder;
use moqui_rtc::audio::FRAME;
use moqui_xmpp::jingle::{iq, Jingle, Jmi};
use moqui_xmpp::minidom::Element;
use moqui_xmpp::s2s::cert::{OneCert, Tls};
use moqui_xmpp::s2s::resolve::{Resolver, Srv};
use moqui_xmpp::s2s::{Connector, S2s, S2sConfig, TcpConnector};
use moqui_xmpp::Router;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::RootCertStore;
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::format::Codec;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};
use tokio::sync::mpsc;

use crate::rtc::{call, open_socket, run_until, text, Peer};

const WAIT: Duration = Duration::from_secs(10);
const NUMBER: &str = "+15550100003";
const OUTSIDE: &str = "+15557770003";

/// The bridge of a number whose JID is elsewhere: its session's place, which nothing answers, as the test's link stands in.
const ELSEWHERE_DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.chat.ChatBridge chatBridgeId="JINGLE_JMPC" typeEnumId="CbtSms" adapterName="sms-jmp-client" name="JMP elsewhere"
        ownerUserId="EX_JOHN_DOE" statusId="CbsNotConnected"
        configJson="{&quot;number&quot;:&quot;+15550100003&quot;,&quot;gateway&quot;:&quot;b.example&quot;,&quot;jid&quot;:&quot;john@example.org&quot;,&quot;password&quot;:&quot;x&quot;,&quot;host&quot;:&quot;127.0.0.1&quot;,&quot;port&quot;:1,&quot;allowInternalAddresses&quot;:true}"/>
</entity-facade-xml>"#;
/// The full JID the stand-in session is bound to.
const BOUND: &str = "john@example.org/moqui-session";

/// A bridge's session that records what the engine sends on it.
struct Recording(mpsc::UnboundedSender<Element>);

impl moqui_core::comms::BridgeLink for Recording {
    fn bound(&self) -> String {
        BOUND.to_string()
    }

    fn send(&self, stanza_xml: &str) -> Result<(), String> {
        let stanza = stanza_xml.parse::<Element>().map_err(|err| err.to_string())?;
        self.0.send(stanza).map_err(|err| err.to_string())
    }
}

/// The JMP bridge of john's number, its gateway the fake Cheogram.
const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.chat.ChatBridge chatBridgeId="JINGLE_JMP" typeEnumId="CbtSms" adapterName="sms-jmp" name="JMP" ownerUserId="EX_JOHN_DOE"
        statusId="CbsNotConnected" configJson="{&quot;number&quot;:&quot;+15550100003&quot;,&quot;gateway&quot;:&quot;b.example&quot;}"/>
</entity-facade-xml>"#;

fn testdata(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../moqui-xmpp/src/s2s/testdata")
        .join(name)
}

fn certified(name: &str) -> Arc<CertifiedKey> {
    let chain: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(testdata(&format!("{name}.pem")))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let key = PrivateKeyDer::from_pem_file(testdata(&format!("{name}.key"))).unwrap();
    Arc::new(CertifiedKey::from_der(chain, key, &rustls::crypto::aws_lc_rs::default_provider()).unwrap())
}

#[derive(Debug)]
struct ServerCert(Arc<CertifiedKey>);

impl ResolvesServerCert for ServerCert {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }
}

struct Inbox(mpsc::UnboundedSender<Element>);

impl Router for Inbox {
    fn route(&self, _domain: &str, stanza: Element, _place: moqui_xmpp::Place) {
        let _ = self.0.send(stanza);
    }
}

struct HostAt(SocketAddr);

impl Resolver for HostAt {
    fn srv<'a>(
        &'a self,
        name: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<Srv>, String>> + Send + 'a>> {
        let address = self.0;
        Box::pin(async move {
            Ok(if name.ends_with("moqui.local") {
                vec![Srv {
                    priority: 0,
                    weight: 0,
                    port: address.port(),
                    target: address.ip().to_string(),
                }]
            } else {
                Vec::new()
            })
        })
    }
}

/// The next stanza to the gateway that `wanted` takes, within [`WAIT`].
fn next(
    rt: &tokio::runtime::Runtime,
    inbox: &mut mpsc::UnboundedReceiver<Element>,
    wanted: impl Fn(&Element) -> bool,
) -> Element {
    rt.block_on(async {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let stanza = tokio::time::timeout_at(deadline, inbox.recv())
                .await
                .expect("a stanza in time")
                .expect("the gateway runs");
            if wanted(&stanza) {
                return stanza;
            }
        }
    })
}

fn jingle_action(stanza: &Element) -> String {
    Jingle::of_iq(stanza).map(|jingle| jingle.action).unwrap_or_default()
}

/// The gateway's media: a str0m full ICE agent on loopback, sending a tone as Opus.
struct GatewayMedia {
    rtc: Rtc,
    udp: UdpSocket,
    mid: Option<Mid>,
    pending: Option<SdpPendingOffer>,
    encoder: OpusEncoder,
    sent: u64,
    heard: usize,
}

impl GatewayMedia {
    fn new() -> GatewayMedia {
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        udp.set_nonblocking(true).unwrap();
        let mut rtc = Rtc::builder()
            .clear_codecs()
            .enable_opus(true, false)
            .enable_pcmu(true, false)
            .build(Instant::now());
        rtc.add_local_candidate(Candidate::host(udp.local_addr().unwrap(), "udp").unwrap());
        GatewayMedia {
            rtc,
            udp,
            mid: None,
            pending: None,
            encoder: OpusEncoder::new(32_000).unwrap(),
            sent: 0,
            heard: 0,
        }
    }

    fn offer(&mut self) -> String {
        let mut change = self.rtc.sdp_api();
        self.mid = Some(change.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None));
        let (offer, pending) = change.apply().unwrap();
        self.pending = Some(pending);
        offer.to_sdp_string()
    }

    fn accept_answer(&mut self, answer: &str) {
        let answer = SdpAnswer::from_sdp_string(answer).unwrap();
        self.rtc
            .sdp_api()
            .accept_answer(self.pending.take().unwrap(), answer)
            .unwrap();
    }

    fn answer(&mut self, offer: &str) -> String {
        let offer = SdpOffer::from_sdp_string(offer).unwrap();
        let answer = self.rtc.sdp_api().accept_offer(offer).unwrap().to_sdp_string();
        self.mid = answer
            .lines()
            .find_map(|line| line.trim().strip_prefix("a=mid:"))
            .map(|mid| Mid::from(mid.trim()));
        answer
    }

    /// One turn: datagrams in, a tone frame out, what str0m sends and hears.
    fn turn(&mut self) {
        let mut buf = [0u8; 2048];
        while let Ok((len, from)) = self.udp.recv_from(&mut buf) {
            let receive = Receive {
                proto: Protocol::Udp,
                source: from,
                destination: self.udp.local_addr().unwrap(),
                contents: (&buf[..len]).try_into().unwrap(),
            };
            let _ = self.rtc.handle_input(Input::Receive(Instant::now(), receive));
        }
        let _ = self.rtc.handle_input(Input::Timeout(Instant::now()));
        if let Some(mid) = self.mid {
            if let Some(writer) = self.rtc.writer(mid) {
                let pt = writer
                    .payload_params()
                    .find(|p| p.spec().codec == Codec::Opus)
                    .map(|p| p.pt());
                if let Some(pt) = pt {
                    let tone: Vec<i16> = (0..FRAME)
                        .map(|n| (((self.sent as usize * FRAME + n) as f64 / 48.0 * 0.44).sin() * 6000.0) as i16)
                        .collect();
                    let packet = self.encoder.encode(&tone).unwrap().to_vec();
                    let time = MediaTime::new(self.sent * 960, Frequency::FORTY_EIGHT_KHZ);
                    let _ = writer.write(pt, Instant::now(), time, packet);
                    self.sent += 1;
                }
            }
        }
        loop {
            match self.rtc.poll_output() {
                Ok(Output::Timeout(_)) | Err(_) => break,
                Ok(Output::Transmit(t)) => {
                    let _ = self.udp.send_to(&t.contents, t.destination);
                }
                Ok(Output::Event(Event::MediaData(_))) => self.heard += 1,
                Ok(Output::Event(_)) => {}
            }
        }
    }
}

/// Drive the gateway's media and john's browser until each has heard `frames`, within `wait`.
fn talk(gateway: &mut GatewayMedia, peer: &mut Peer, wait: Duration, frames: usize) {
    let deadline = Instant::now() + wait;
    while Instant::now() < deadline && (gateway.heard < frames || peer.received < frames) {
        gateway.turn();
        run_until(&mut [&mut *peer], Duration::from_millis(5), |_| true);
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn in_context<T>(factory: &Arc<moqui_core::context::ExecutionContextFactory>, body: impl FnOnce() -> T) -> T {
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    body()
}

#[test]
fn a_jmp_numbers_jingle_calls_ring_and_are_heard_each_way() {
    if !crate::common::own_process() {
        return;
    }
    let started = Instant::now();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let remote_listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let remote_address = remote_listener.local_addr().unwrap();
    // the host's certificate, self-signed for its domain: its streams go by dialback
    let issued = rcgen::generate_simple_self_signed(vec!["moqui.local".to_string()]).unwrap();
    let pem = |label: &str, der: &[u8]| {
        let body = STANDARD.encode(der);
        let lines: Vec<&str> = body
            .as_bytes()
            .chunks(64)
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect();
        format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
    };
    let cert = pem("CERTIFICATE", issued.cert.der());
    let key = pem("PRIVATE KEY", &issued.signing_key.serialize_der());
    let ca_file = testdata("ca.pem").to_string_lossy().into_owned();
    let hosts = format!("b.example={remote_address}");
    let gate = crate::common::start_with_conf_files(
        "jingle",
        Some(DATA),
        r#"<xmpp-server port="" tls-port=""/>"#,
        &[
            ("moqui_conf__xmpp_server__enabled", "true"),
            ("moqui_conf__xmpp_server__domain", "moqui.local"),
            ("moqui_conf__xmpp_server__s2s_enabled", "true"),
            ("moqui_conf__xmpp_server__s2s_port", "0"),
            ("moqui_conf__xmpp_server__s2s_host", "127.0.0.1"),
            ("moqui_conf__xmpp_server__s2s_allow_internal", "true"),
            ("moqui_conf__xmpp_server__s2s_ca_file", &ca_file),
            ("moqui_conf__xmpp_server__s2s_hosts", &hosts),
            ("moqui_conf__xmpp_server__dialback_secret", "the host's dialback secret"),
            ("moqui_conf__media_server__enabled", "true"),
            ("moqui_conf__media_server__port", "0"),
            ("moqui_conf__sip_server__enabled", "true"),
            ("moqui_conf__sip_server__port", "0"),
            ("moqui_conf__sip_server__rtp_ports", "42400-42499"),
            ("moqui_conf__sip_server__rtp_host", "127.0.0.1"),
        ],
        &[("cert/default.crt", &cert), ("cert/default.key", &key)],
    );
    let http = gate.server.address();
    let host_s2s = gate.server.xmpp_s2s_address().expect("the s2s port is up");
    let factory = Arc::clone(gate.server.factory());

    // john's JMP number: its texts and its calls by its bridge; his caller ID and outbound calls
    in_context(&factory, || {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            let status = call("org.moqui.call.VoiceServices.get#VoiceStatus", &[]);
            let up = |key: &str| matches!(status.get(key), Some(Value::List(list)) if !list.is_empty());
            if up("sipNodeList") && up("mediaNodeList") {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let john = moqui_core::user::current_user_id().unwrap().expect("john is signed in");
        call(
            "org.moqui.call.VoiceServices.store#PhoneNumber",
            &[
                ("phoneNumber", Value::string(NUMBER)),
                ("messagingBridgeId", Value::string("JINGLE_JMP")),
                ("callsByEnumId", Value::string("PcbBridge")),
                ("routeTypeEnumId", Value::string("PnrUser")),
                ("routeId", Value::string(&john)),
            ],
        );
        call(
            "org.moqui.call.VoiceServices.grant#CallerId",
            &[("phoneNumber", Value::string(NUMBER)), ("userId", Value::string(&john))],
        );
        call(
            "org.moqui.call.VoiceServices.store#VoiceUserSetting",
            &[
                ("userId", Value::string(&john)),
                ("outboundEnabled", Value::string("Y")),
            ],
        );
    });
    let cookie = crate::common::sign_in(http, "john.doe", "moqui");
    factory.flush_sessions().unwrap();

    // the gateway, b.example, trusting only the test CA
    let (tx, mut inbox) = mpsc::unbounded_channel();
    let gateway = {
        let _entered = rt.enter();
        let mut roots = RootCertStore::empty();
        for cert in CertificateDer::pem_file_iter(testdata("ca.pem")).unwrap() {
            roots.add(cert.unwrap()).unwrap();
        }
        let key = certified("b");
        let tls = Tls::new(
            Arc::new(ServerCert(Arc::clone(&key))),
            Some(Arc::new(OneCert(key))),
            Arc::new(roots),
        );
        let connector: Arc<dyn Connector> = Arc::new(TcpConnector);
        S2s::new(
            S2sConfig::for_domains(vec!["b.example".to_string()], b"the gateway's secret".to_vec()),
            tls,
            Arc::new(Inbox(tx)),
            Arc::new(HostAt(host_s2s)),
            connector,
        )
        .unwrap()
    };
    let accepting = Arc::clone(&gateway);
    rt.spawn(async move {
        while let Ok((stream, peer)) = remote_listener.accept().await {
            tokio::spawn(moqui_xmpp::s2s::stream::accept(
                Arc::clone(&accepting),
                stream,
                peer,
                false,
            ));
        }
    });
    let caller = format!("{OUTSIDE}@b.example/phone");
    let number_jid = format!("{NUMBER}@moqui.local");

    // ---- in: proposed, proceeded, initiated, rung, answered, heard each way, terminated ----
    gateway
        .send(
            Jmi::Propose {
                id: "call-in".to_string(),
                audio: true,
            }
            .message("p1", &caller, &number_jid),
        )
        .unwrap();
    let proceed = next(&rt, &mut inbox, |stanza| Jmi::of_message(stanza).is_some());
    assert_eq!(
        Jmi::of_message(&proceed),
        Some(Jmi::Proceed {
            id: "call-in".to_string()
        })
    );
    let ours = proceed.attr("from").unwrap().to_string();
    assert_eq!(ours, format!("{number_jid}/moqui"));
    let mut media = GatewayMedia::new();
    let mut initiate = Jingle::from_sdp(&media.offer(), "session-initiate", "call-in", "initiator").unwrap();
    initiate.initiator = caller.clone();
    gateway.send(iq("si1", &caller, &ours, &initiate)).unwrap();
    let acked = next(&rt, &mut inbox, |stanza| stanza.attr("id") == Some("si1"));
    assert_eq!(acked.attr("type"), Some("result"), "{}", String::from(&acked));
    let ringing = next(&rt, &mut inbox, |stanza| jingle_action(stanza) == "session-info");
    assert_eq!(Jingle::of_iq(&ringing).unwrap().info.as_deref(), Some("ringing"));
    let (call_id, web_leg) = in_context(&factory, || {
        let active = call("org.moqui.call.CallServices.find#ActiveCalls", &[]);
        let call_id = match active.get("callList") {
            Some(Value::List(list)) => match list.first() {
                Some(Value::Map(row)) => row.get("callSessionId").map(to_plain_string).unwrap_or_default(),
                _ => String::new(),
            },
            _ => String::new(),
        };
        assert!(!call_id.is_empty(), "the Jingle call rings for john: {active:?}");
        let answered = call(
            "org.moqui.call.CallServices.answer#Call",
            &[("callSessionId", Value::string(&call_id))],
        );
        (call_id, text(&answered, "callLegId"))
    });
    let accept = next(&rt, &mut inbox, |stanza| jingle_action(stanza) == "session-accept");
    media.accept_answer(&Jingle::of_iq(&accept).unwrap().to_sdp().expect("an answer"));
    let mut peer = Peer::new(open_socket(http, &cookie), &call_id, &web_leg);
    peer.join();
    talk(&mut media, &mut peer, Duration::from_secs(8), 20);
    assert!(
        peer.received >= 20,
        "john's browser hears the caller: {} frames",
        peer.received
    );
    assert!(media.heard >= 20, "the caller hears the call: {} frames", media.heard);
    let terminate = Jingle {
        action: "session-terminate".to_string(),
        sid: "call-in".to_string(),
        reason: Some("success".to_string()),
        ..Jingle::default()
    };
    gateway.send(iq("st1", &caller, &ours, &terminate)).unwrap();
    let ended = run_until(&mut [&mut peer], Duration::from_secs(5), |p| {
        p[0].frame("ended").is_some()
    });
    assert!(ended, "the call ends when the gateway terminates it: {:?}", peer.frames);

    // ---- out: john calls an outside number from it; the gateway proceeds, accepts, and both are heard ----
    let placed = in_context(&factory, || {
        call(
            "org.moqui.call.VoiceServices.place#PhoneCall",
            &[
                ("phoneNumber", Value::string(OUTSIDE)),
                ("fromNumber", Value::string(NUMBER)),
            ],
        )
    });
    let (call_id, web_leg) = (text(&placed, "callSessionId"), text(&placed, "callLegId"));
    let propose = next(&rt, &mut inbox, |stanza| {
        matches!(Jmi::of_message(stanza), Some(Jmi::Propose { .. }))
    });
    assert_eq!(propose.attr("to"), Some(format!("{OUTSIDE}@b.example").as_str()));
    let Some(Jmi::Propose { id, audio: true }) = Jmi::of_message(&propose) else {
        panic!("an audio proposal: {}", String::from(&propose));
    };
    let from_ours = propose.attr("from").unwrap().to_string();
    gateway
        .send(Jmi::Proceed { id: id.clone() }.message("p2", &caller, &from_ours))
        .unwrap();
    let initiate = next(&rt, &mut inbox, |stanza| jingle_action(stanza) == "session-initiate");
    assert_eq!(initiate.attr("to"), Some(caller.as_str()));
    let offered = Jingle::of_iq(&initiate).unwrap();
    assert_eq!(offered.sid, id);
    let mut media = GatewayMedia::new();
    let answer = media.answer(&offered.to_sdp().expect("an offer"));
    let accept = Jingle::from_sdp(&answer, "session-accept", &id, "initiator").unwrap();
    gateway.send(iq("sa2", &caller, &from_ours, &accept)).unwrap();
    let mut peer = Peer::new(open_socket(http, &cookie), &call_id, &web_leg);
    peer.join();
    talk(&mut media, &mut peer, Duration::from_secs(8), 20);
    assert!(
        peer.received >= 20,
        "john's browser hears the outside number: {} frames",
        peer.received
    );
    assert!(
        media.heard >= 20,
        "the outside number hears john's call: {} frames",
        media.heard
    );
    // john hangs up: the gateway gets session-terminate
    peer.send(serde_json::json!({"rtc": "leave", "id": 5}));
    let terminated = next(&rt, &mut inbox, |stanza| jingle_action(stanza) == "session-terminate");
    assert_eq!(Jingle::of_iq(&terminated).unwrap().sid, id);

    gateway.stop();
    drop(gate);
    moqui_lib::test_budget::assert_within(started);
}

#[test]
fn a_jmp_number_at_a_jid_elsewhere_takes_and_places_its_calls_on_the_bridges_session() {
    if !crate::common::own_process() {
        return;
    }
    let started = Instant::now();
    let gate = crate::common::start_with_conf_files(
        "jingle-elsewhere",
        Some(ELSEWHERE_DATA),
        "",
        &[
            ("moqui_conf__media_server__enabled", "true"),
            ("moqui_conf__media_server__port", "0"),
            ("moqui_conf__sip_server__enabled", "true"),
            ("moqui_conf__sip_server__port", "0"),
            ("moqui_conf__sip_server__rtp_ports", "42500-42599"),
            ("moqui_conf__sip_server__rtp_host", "127.0.0.1"),
        ],
        &[],
    );
    let http = gate.server.address();
    let factory = Arc::clone(gate.server.factory());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    // the session's stand-in: what the engine sends on it comes here
    let (tx, mut inbox) = mpsc::unbounded_channel();
    let link: Arc<dyn moqui_core::comms::BridgeLink> = Arc::new(Recording(tx));
    moqui_core::comms::install_bridge_link("JINGLE_JMPC", Arc::clone(&link));
    in_context(&factory, || {
        let until = Instant::now() + Duration::from_secs(5);
        let mut node = String::new();
        while Instant::now() < until {
            let status = call("org.moqui.call.VoiceServices.get#VoiceStatus", &[]);
            if let Some(Value::List(list)) = status.get("sipNodeList") {
                if let Some(Value::Map(row)) = list.first() {
                    node = row.get("instanceId").map(to_plain_string).unwrap_or_default();
                }
            }
            if !node.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!node.is_empty(), "the SIP engine runs");
        let john = moqui_core::user::current_user_id().unwrap().expect("john is signed in");
        call(
            "org.moqui.call.VoiceServices.store#PhoneNumber",
            &[
                ("phoneNumber", Value::string(NUMBER)),
                ("messagingBridgeId", Value::string("JINGLE_JMPC")),
                ("callsByEnumId", Value::string("PcbBridge")),
                ("routeTypeEnumId", Value::string("PnrUser")),
                ("routeId", Value::string(&john)),
            ],
        );
        call(
            "org.moqui.call.VoiceServices.grant#CallerId",
            &[("phoneNumber", Value::string(NUMBER)), ("userId", Value::string(&john))],
        );
        call(
            "org.moqui.call.VoiceServices.store#VoiceUserSetting",
            &[
                ("userId", Value::string(&john)),
                ("outboundEnabled", Value::string("Y")),
            ],
        );
        // this node holds the bridge's session (its lease), as the client adapter's coordinator claims it
        let facade = factory.entity().unwrap();
        let _authz =
            moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::disable_authz);
        let mut lock = facade.make_value(moqui_core::cluster::lock::ENTITY).unwrap();
        lock.set("lockScope", Value::string("EdgeSender"));
        lock.set("lockKey", Value::string("jmp-client:JINGLE_JMPC"));
        lock.set("leaseToken", Value::string("fixture-claim"));
        lock.set("claimedDate", Value::Timestamp(jiff::Timestamp::now()));
        lock.set("leaseOwner", Value::string(format!("{node}#test")));
        lock.set(
            "leaseExpireDate",
            Value::Timestamp(jiff::Timestamp::now() + jiff::SignedDuration::from_secs(600)),
        );
        lock.create_or_update(&facade).unwrap();
    });
    let cookie = crate::common::sign_in(http, "john.doe", "moqui");
    factory.flush_sessions().unwrap();
    let from_gateway = moqui_core::comms::JingleFrom::Bridge {
        bridge_id: "JINGLE_JMPC".to_string(),
        number: NUMBER.to_string(),
        domain: "b.example".to_string(),
    };
    let hand = |stanza: Element| {
        assert!(moqui_core::comms::jingle_to_engine(
            &from_gateway,
            &String::from(&stanza)
        ))
    };
    let caller = format!("{OUTSIDE}@b.example/phone");

    // ---- in: a proposal to john's own JID (a received carbon's) is proceeded from the session's JID ----
    hand(
        Jmi::Propose {
            id: "call-in".to_string(),
            audio: true,
        }
        .message("p1", &caller, "john@example.org"),
    );
    let proceed = next(&rt, &mut inbox, |stanza| Jmi::of_message(stanza).is_some());
    assert_eq!(proceed.attr("from"), Some(BOUND));
    assert_eq!(proceed.attr("to"), Some(caller.as_str()));
    let mut media = GatewayMedia::new();
    let mut initiate = Jingle::from_sdp(&media.offer(), "session-initiate", "call-in", "initiator").unwrap();
    initiate.initiator = caller.clone();
    hand(iq("si1", &caller, BOUND, &initiate));
    let ringing = next(&rt, &mut inbox, |stanza| jingle_action(stanza) == "session-info");
    assert_eq!(ringing.attr("from"), Some(BOUND));
    let (call_id, web_leg) = in_context(&factory, || {
        let active = call("org.moqui.call.CallServices.find#ActiveCalls", &[]);
        let call_id = match active.get("callList") {
            Some(Value::List(list)) => match list.first() {
                Some(Value::Map(row)) => row.get("callSessionId").map(to_plain_string).unwrap_or_default(),
                _ => String::new(),
            },
            _ => String::new(),
        };
        assert!(
            !call_id.is_empty(),
            "the call on the bridge's session rings for john: {active:?}"
        );
        let answered = call(
            "org.moqui.call.CallServices.answer#Call",
            &[("callSessionId", Value::string(&call_id))],
        );
        (call_id, text(&answered, "callLegId"))
    });
    let accept = next(&rt, &mut inbox, |stanza| jingle_action(stanza) == "session-accept");
    media.accept_answer(&Jingle::of_iq(&accept).unwrap().to_sdp().expect("an answer"));
    let mut peer = Peer::new(open_socket(http, &cookie), &call_id, &web_leg);
    peer.join();
    talk(&mut media, &mut peer, Duration::from_secs(6), 15);
    assert!(peer.received >= 15, "john hears the caller: {} frames", peer.received);
    assert!(media.heard >= 15, "the caller hears john: {} frames", media.heard);
    let terminate = Jingle {
        action: "session-terminate".to_string(),
        sid: "call-in".to_string(),
        reason: Some("success".to_string()),
        ..Jingle::default()
    };
    hand(iq("st1", &caller, BOUND, &terminate));
    assert!(run_until(&mut [&mut peer], Duration::from_secs(5), |p| p[0]
        .frame("ended")
        .is_some()));

    // ---- out: john's call is proposed on the session, from its JID, and set up there ----
    in_context(&factory, || {
        call(
            "org.moqui.call.VoiceServices.place#PhoneCall",
            &[
                ("phoneNumber", Value::string(OUTSIDE)),
                ("fromNumber", Value::string(NUMBER)),
            ],
        )
    });
    let propose = next(&rt, &mut inbox, |stanza| {
        matches!(Jmi::of_message(stanza), Some(Jmi::Propose { .. }))
    });
    assert_eq!(propose.attr("from"), Some(BOUND));
    assert_eq!(propose.attr("to"), Some(format!("{OUTSIDE}@b.example").as_str()));
    let Some(Jmi::Propose { id, audio: true }) = Jmi::of_message(&propose) else {
        panic!("an audio proposal: {}", String::from(&propose));
    };
    hand(Jmi::Proceed { id: id.clone() }.message("p2", &caller, BOUND));
    let initiate = next(&rt, &mut inbox, |stanza| jingle_action(stanza) == "session-initiate");
    assert_eq!(
        (initiate.attr("from"), initiate.attr("to")),
        (Some(BOUND), Some(caller.as_str()))
    );

    moqui_core::comms::remove_bridge_link("JINGLE_JMPC", &link);
    drop(gate);
    moqui_lib::test_budget::assert_within(started);
}
