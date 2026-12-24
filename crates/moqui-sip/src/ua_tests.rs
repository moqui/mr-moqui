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

//! The V1 spike's cases (plans/archive/Comms-Framework.md §5.7) against an in-process fake trunk: a raw SIP peer on a loopback
//! UDP socket that plays the provider's part message by message (so it can fork, cross a CANCEL and challenge as a
//! test needs), and for TLS a second user agent as the far end. The media of a call runs between two
//! [`crate::media::PhoneMedia`] over real loopback sockets.

use std::net::SocketAddr;
use std::time::Duration;

use base64::Engine as _;
use rsipstack::sip::{Request, SipMessage};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;

use super::*;
use crate::digest::{Algorithm, Authorization, NonceBook, Verdict};
use crate::media::{PhoneMedia, Received};
use crate::resolve::tests::Fixed;
use crate::sdp::{self, Direction, LocalMedia};
use crate::srtp::MasterKey;

const WAIT: Duration = Duration::from_secs(3);
const TRUNK_REALM: &str = "fake.trunk";

/// The provider's side, message by message.
struct FakeTrunk {
    socket: UdpSocket,
    addr: SocketAddr,
    nonces: NonceBook,
}

/// Whether these loopback addresses can be bound. Linux routes all of 127/8 to lo, so there a failure is the test's; macOS
/// has only 127.0.0.1 unless lo0 gets aliases (`sudo ifconfig lo0 alias 127.0.0.2 up`, and so on), so a test of separate
/// source addresses says it is skipped and passes there.
async fn loopback_sources(ips: &[&str]) -> bool {
    for ip in ips {
        match UdpSocket::bind(format!("{ip}:0")).await {
            Ok(_) => {}
            Err(err) if cfg!(not(target_os = "linux")) && err.kind() == std::io::ErrorKind::AddrNotAvailable => {
                println!("skipping: {ip} is not a local address on this host; alias it on lo0 to run this test");
                return false;
            }
            Err(err) => panic!("{ip}: {err}"),
        }
    }
    true
}

impl FakeTrunk {
    async fn on(ip: &str) -> FakeTrunk {
        let socket = UdpSocket::bind(format!("{ip}:0")).await.unwrap();
        let addr = socket.local_addr().unwrap();
        FakeTrunk {
            socket,
            addr,
            nonces: NonceBook::new(TRUNK_REALM, 60),
        }
    }

    async fn recv(&self, wait: Duration) -> Option<(SipMessage, SocketAddr)> {
        let mut buf = vec![0u8; 8192];
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let (len, from) = tokio::time::timeout_at(deadline, self.socket.recv_from(&mut buf))
                .await
                .ok()?
                .ok()?;
            let Ok(text) = std::str::from_utf8(&buf[..len]) else {
                continue;
            };
            if text.trim().is_empty() {
                continue;
            }
            if let Ok(message) = SipMessage::try_from(text) {
                return Some((message, from));
            }
        }
    }

    /// The next request of `method`, skipping retransmissions and anything else.
    async fn request(&self, method: Method) -> (Request, SocketAddr) {
        self.try_request(method.clone(), WAIT)
            .await
            .unwrap_or_else(|| panic!("no {method}"))
    }

    async fn try_request(&self, method: Method, wait: Duration) -> Option<(Request, SocketAddr)> {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            match self.recv(left).await? {
                (SipMessage::Request(req), from) if req.method == method => return Some((req, from)),
                _ => continue,
            }
        }
    }

    async fn response(&self, code: u16) -> Response {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            match self.recv(left).await {
                Some((SipMessage::Response(resp), _)) if u16::from(resp.status_code.clone()) == code => return resp,
                Some(_) => continue,
                None => panic!("no {code}"),
            }
        }
    }

    async fn send(&self, text: &str, to: SocketAddr) {
        self.socket.send_to(text.as_bytes(), to).await.unwrap();
    }

    /// A response to `req` with this To tag, extra header lines and body.
    async fn reply(&self, req: &Request, to: SocketAddr, code: u16, tag: &str, extra: &str, body: &str) {
        let vias: String = header_values(&req.headers, "Via")
            .iter()
            .map(|v| format!("Via: {v}\r\n"))
            .collect();
        let to_header = req.to_header().unwrap().value().to_string();
        let to_header = if to_header.contains(";tag=") || tag.is_empty() {
            to_header
        } else {
            format!("{to_header};tag={tag}")
        };
        let content = if body.is_empty() {
            String::new()
        } else {
            "Content-Type: application/sdp\r\n".to_string()
        };
        let text = format!(
            "SIP/2.0 {code} Reason\r\n{vias}From: {}\r\nTo: {to_header}\r\nCall-ID: {}\r\nCSeq: {}\r\n\
             Contact: <sip:trunk@{}>\r\n{extra}{content}Content-Length: {}\r\n\r\n{body}",
            req.from_header().unwrap().value(),
            req.call_id_header().unwrap().value(),
            req.cseq_header().unwrap().value(),
            self.addr,
            body.len()
        );
        self.send(&text, to).await;
    }

    fn challenge(&self, header: &str) -> String {
        self.challenge_of(header, Algorithm::Sha256)
    }

    fn challenge_of(&self, header: &str, algorithm: Algorithm) -> String {
        let value = &self.nonces.challenges(now_secs(), &[algorithm], false, None)[0];
        format!("{header}: {value}\r\n")
    }

    fn check(&mut self, req: &Request, header: &str, password: &str) -> Verdict {
        let value = header_values(&req.headers, header).pop().expect("credentials");
        let auth = Authorization::parse(&value).unwrap();
        self.nonces
            .verify(&auth, &req.method.to_string(), Some(password), now_secs(), None)
    }

    /// A new request to the UA at `ua`, as the provider sends an inbound call.
    async fn invite(&self, ua: SocketAddr, call_id: &str, to: &str, from: &str, body: &str) {
        let text = format!(
            "INVITE sip:{to}@{ua} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bK-{call_id}\r\nMax-Forwards: 70\r\n\
             From: \"Caller\" <sip:{from}@{}>;tag=trunk-{call_id}\r\nTo: <sip:{to}@{ua}>\r\nCall-ID: {call_id}\r\n\
             CSeq: 1 INVITE\r\nContact: <sip:trunk@{}>\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{body}",
            self.addr,
            self.addr,
            self.addr,
            body.len()
        );
        self.send(&text, ua).await;
    }
}

struct Harness {
    ua: Ua,
    events: mpsc::UnboundedReceiver<UaEvent>,
    addr: SocketAddr,
}

impl Harness {
    async fn start() -> Harness {
        Harness::resolving(None).await
    }

    /// A UA whose trunk hosts are looked up in `resolver`.
    async fn resolving(resolver: Option<Arc<dyn Resolver>>) -> Harness {
        let (tx, events) = mpsc::unbounded_channel();
        let ua = Ua::start(
            UaConfig {
                udp: Some("127.0.0.1:0".parse().unwrap()),
                realm: "moqui.test".to_string(),
                guard: GuardPolicy {
                    limit: 3,
                    window: Duration::from_secs(60),
                    block: Duration::from_secs(600),
                },
                resolver,
                ..Default::default()
            },
            tx,
        )
        .await
        .unwrap();
        let addr = ua.bound().udp.unwrap();
        Harness { ua, events, addr }
    }

    async fn event(&mut self) -> UaEvent {
        tokio::time::timeout(WAIT, self.events.recv())
            .await
            .expect("an event in time")
            .expect("events open")
    }

    /// The next event that is not a ringing or a trunk status.
    async fn main_event(&mut self) -> UaEvent {
        loop {
            match self.event().await {
                UaEvent::Ringing { .. } | UaEvent::TrunkStatus { .. } => continue,
                other => return other,
            }
        }
    }
}

fn trunk_config(trunk: &FakeTrunk, register: bool) -> TrunkConfig {
    TrunkConfig {
        id: "T1".to_string(),
        host: trunk.addr.ip().to_string(),
        port: Some(trunk.addr.port()),
        transport: Transport::Udp,
        credentials: Credentials {
            username: "acct".to_string(),
            password: "pw-of-acct".to_string(),
            realm: Some(TRUNK_REALM.to_string()),
            algorithms: vec![Algorithm::Sha256],
            ..Default::default()
        },
        domain: None,
        register,
        inbound: Vec::new(),
        inbound_digest: false,
        srtp: false,
        own_number: None,
    }
}

/// A trunk to a PBX, whose calls in may sign in with its digest credentials from anywhere.
fn pbx_config(trunk: &FakeTrunk, id: &str, username: &str, password: &str) -> TrunkConfig {
    let mut config = trunk_config(trunk, false);
    config.id = id.to_string();
    config.credentials.username = username.to_string();
    config.credentials.password = password.to_string();
    config.inbound_digest = true;
    config
}

/// An INVITE from `from` signed with `username` and `password` for the challenge the UA gave it, as a PBX sends one.
async fn signed_invite(h: &Harness, from: &FakeTrunk, call_id: &str, username: &str, password: &str, offer: &str) {
    from.invite(h.addr, &format!("{call_id}-0"), "+15551230000", "200", offer)
        .await;
    let challenge = header_values(&from.response(407).await.headers, "Proxy-Authenticate");
    let parsed = Challenge::parse(&challenge[0]).unwrap();
    let credentials = Credentials {
        username: username.to_string(),
        password: password.to_string(),
        ..Default::default()
    };
    let uri = format!("sip:+15551230000@{}", h.addr);
    let auth = digest::answer(&credentials, &parsed, "INVITE", &uri, "cx").unwrap();
    let text = format!(
        "INVITE {uri} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bK-{call_id}\r\nMax-Forwards: 70\r\n\
         From: <sip:200@{}>;tag={call_id}\r\nTo: <{uri}>\r\nCall-ID: {call_id}\r\nCSeq: 1 INVITE\r\nProxy-Authorization: {auth}\r\n\
         Contact: <sip:200@{}>\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{offer}",
        from.addr,
        from.addr,
        from.addr,
        offer.len()
    );
    from.send(&text, h.addr).await;
}

async fn media_socket() -> (UdpSocket, SocketAddr) {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let addr = socket.local_addr().unwrap();
    (socket, addr)
}

fn tone(hz: f64, tick: usize) -> Vec<i16> {
    (0..moqui_rtc::audio::FRAME)
        .map(|i| {
            let t = (tick * moqui_rtc::audio::FRAME + i) as f64 / 48_000.0;
            (8000.0 * (2.0 * std::f64::consts::PI * hz * t).sin()) as i16
        })
        .collect()
}

async fn receive_all(socket: &UdpSocket, media: &mut PhoneMedia, digits: &mut String) {
    let mut buf = vec![0u8; 2048];
    while let Ok(Ok((len, from))) = tokio::time::timeout(Duration::from_millis(30), socket.recv_from(&mut buf)).await {
        if let Received::Digit(d) = media.receive(from, &buf[..len]) {
            digits.push(d);
        }
    }
}

/// 40 ticks of media both ways over the two sockets: what each side heard (frames above -30 dBov) and the digits.
async fn exchange(
    ours: (&UdpSocket, &mut PhoneMedia),
    theirs: (&UdpSocket, &mut PhoneMedia),
    send_digits: &str,
) -> (usize, usize, String) {
    let (our_socket, our_media) = ours;
    let (their_socket, their_media) = theirs;
    our_media.send_digits(send_digits);
    let mut digits = String::new();
    let mut ignore = String::new();
    let (mut we_heard, mut they_heard) = (0, 0);
    let mut pcm = Vec::new();
    for tick in 0..40 {
        if let Some(p) = our_media.send(&tone(440.0, tick)) {
            our_socket.send_to(&p, our_media.remote()).await.unwrap();
        }
        if let Some(p) = their_media.send(&tone(700.0, tick)) {
            their_socket.send_to(&p, their_media.remote()).await.unwrap();
        }
        receive_all(their_socket, their_media, &mut digits).await;
        receive_all(our_socket, our_media, &mut ignore).await;
        if our_media.pull(&mut pcm) && moqui_rtc::audio::level_dbov(&pcm) > -30.0 {
            we_heard += 1;
        }
        if their_media.pull(&mut pcm) && moqui_rtc::audio::level_dbov(&pcm) > -30.0 {
            they_heard += 1;
        }
    }
    (we_heard, they_heard, digits)
}

#[tokio::test]
async fn a_trunk_registers_with_its_realm_and_a_foreign_realm_is_refused() {
    let mut trunk = FakeTrunk::on("127.0.0.1").await;
    let mut h = Harness::start().await;
    h.ua.set_trunks(vec![trunk_config(&trunk, true)]).await;
    let (first, from) = trunk.request(Method::Register).await;
    assert!(header_values(&first.headers, "Authorization").is_empty());
    assert!(header_values(&first.headers, "Contact")[0].contains(&format!("{}", h.addr.port())));
    trunk
        .reply(&first, from, 401, "", &trunk.challenge("WWW-Authenticate"), "")
        .await;
    let (second, from) = trunk.request(Method::Register).await;
    assert_eq!(trunk.check(&second, "Authorization", "pw-of-acct"), Verdict::Valid);
    let contact = header_values(&second.headers, "Contact")[0].clone();
    trunk
        .reply(
            &second,
            from,
            200,
            "",
            &format!("Contact: {contact};expires=60\r\n"),
            "",
        )
        .await;
    match h.event().await {
        UaEvent::TrunkStatus { trunk, state } => assert_eq!((trunk.as_str(), state), ("T1", TrunkState::Registered)),
        other => panic!("{other:?}"),
    }

    // a registrar that challenges for another realm gets no credentials
    let evil = FakeTrunk {
        nonces: NonceBook::new("evil.example", 60),
        ..FakeTrunk::on("127.0.0.1").await
    };
    let mut h2 = Harness::start().await;
    h2.ua.set_trunks(vec![trunk_config(&evil, true)]).await;
    let (first, from) = evil.request(Method::Register).await;
    evil.reply(&first, from, 401, "", &evil.challenge("WWW-Authenticate"), "")
        .await;
    match h2.event().await {
        UaEvent::TrunkStatus {
            state: TrunkState::Failed(why),
            ..
        } => assert!(why.contains("realm"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(evil
        .try_request(Method::Register, Duration::from_millis(300))
        .await
        .is_none());
    h.ua.shutdown();
    h2.ua.shutdown();
}

/// A trunk that asks for the MD5 digest is answered with it, and not when `sip-server@md5-digest` is off, though its
/// credentials allow MD5: no answer goes out, and the trunk is down with the reason (ASVS 11.4.1).
#[tokio::test]
async fn a_trunks_md5_challenge_is_answered_only_while_md5_is_on() {
    for refuse_md5 in [false, true] {
        let trunk = FakeTrunk::on("127.0.0.1").await;
        let (tx, mut events) = mpsc::unbounded_channel();
        let ua = Ua::start(
            UaConfig {
                udp: Some("127.0.0.1:0".parse().unwrap()),
                realm: "moqui.test".to_string(),
                refuse_md5,
                ..Default::default()
            },
            tx,
        )
        .await
        .unwrap();
        let mut config = trunk_config(&trunk, true);
        config.credentials.algorithms = vec![Algorithm::Md5];
        ua.set_trunks(vec![config]).await;
        let (first, from) = trunk.request(Method::Register).await;
        let challenge = trunk.challenge_of("WWW-Authenticate", Algorithm::Md5);
        trunk.reply(&first, from, 401, "", &challenge, "").await;
        let answer = trunk.try_request(Method::Register, Duration::from_millis(300)).await;
        if refuse_md5 {
            assert!(answer.is_none(), "{answer:?}");
            match tokio::time::timeout(WAIT, events.recv()).await.unwrap().unwrap() {
                UaEvent::TrunkStatus {
                    state: TrunkState::Failed(why),
                    ..
                } => assert!(why.contains("asks for MD5"), "{why}"),
                other => panic!("{other:?}"),
            }
        } else {
            let (answer, _) = answer.expect("the challenge is answered");
            let value = header_values(&answer.headers, "Authorization")
                .pop()
                .expect("credentials");
            assert_eq!(Authorization::parse(&value).unwrap().algorithm, Some(Algorithm::Md5));
        }
        ua.shutdown();
    }
}

#[tokio::test]
async fn an_outbound_call_with_a_challenge_media_dtmf_and_hangup() {
    let mut trunk = FakeTrunk::on("127.0.0.1").await;
    let mut h = Harness::start().await;
    h.ua.set_trunks(vec![trunk_config(&trunk, false)]).await;
    let (our_socket, our_addr) = media_socket().await;
    let local = LocalMedia::new(our_addr.ip(), our_addr.port(), None);
    h.ua.dial(DialRequest {
        leg: "L1".to_string(),
        trunk: "T1".to_string(),
        to: "+15551230000".to_string(),
        from: "+15559870000".to_string(),
        from_name: Some("Moqui".to_string()),
        offer: sdp::offer(&local),
        ring_timeout: Duration::from_secs(30),
        headers: Vec::new(),
    })
    .unwrap();
    let (invite, from) = trunk.request(Method::Invite).await;
    assert!(invite.uri.to_string().contains("+15551230000"));
    trunk
        .reply(&invite, from, 407, "t1", &trunk.challenge("Proxy-Authenticate"), "")
        .await;
    let (invite, from) = trunk.request(Method::Invite).await;
    assert_eq!(
        trunk.check(&invite, "Proxy-Authorization", "pw-of-acct"),
        Verdict::Valid
    );
    // the provider's media
    let (their_socket, their_addr) = media_socket().await;
    let offer = sdp::parse(&String::from_utf8_lossy(&invite.body)).unwrap();
    let (answer, their_side) = sdp::answer(&offer, &LocalMedia::new(their_addr.ip(), their_addr.port(), None)).unwrap();
    trunk.reply(&invite, from, 180, "t2", "", "").await;
    trunk.reply(&invite, from, 200, "t2", "", &answer).await;
    assert!(matches!(h.event().await, UaEvent::Ringing { leg } if leg == "L1"));
    let answered = match h.main_event().await {
        UaEvent::Answered { leg, answer } if leg == "L1" => answer,
        other => panic!("{other:?}"),
    };
    trunk.request(Method::Ack).await;
    let our_side = sdp::accept(&local, &sdp::parse(&answered).unwrap()).unwrap();
    let mut ours = PhoneMedia::new(&our_side).unwrap();
    let mut theirs = PhoneMedia::new(&their_side).unwrap();
    let (we_heard, they_heard, digits) = exchange((&our_socket, &mut ours), (&their_socket, &mut theirs), "5#").await;
    assert!(we_heard > 20 && they_heard > 10, "heard {we_heard} {they_heard}");
    assert_eq!(digits, "5#");

    h.ua.hangup("L1");
    let (bye, from) = trunk.request(Method::Bye).await;
    trunk.reply(&bye, from, 200, "", "", "").await;
    assert!(matches!(h.main_event().await, UaEvent::Ended { leg, reason: EndReason::Hangup } if leg == "L1"));
    h.ua.shutdown();
}

#[tokio::test]
async fn an_inbound_call_rings_is_answered_and_the_far_end_hangs_up() {
    let trunk = FakeTrunk::on("127.0.0.1").await;
    let mut h = Harness::start().await;
    h.ua.set_trunks(vec![trunk_config(&trunk, false)]).await;
    let (their_socket, their_addr) = media_socket().await;
    let their_local = LocalMedia::new(their_addr.ip(), their_addr.port(), None);
    trunk
        .invite(
            h.addr,
            "in-1",
            "+15551230000",
            "+15557770000",
            &sdp::offer(&their_local),
        )
        .await;
    let (our_socket, our_addr) = media_socket().await;
    let our_side = match h.main_event().await {
        UaEvent::Incoming(call) => {
            assert_eq!((call.trunk_id.as_str(), call.to.as_str()), ("T1", "+15551230000"));
            assert_eq!(
                (call.from.as_str(), call.from_name.as_deref()),
                ("+15557770000", Some("Caller"))
            );
            let (answer, settled) = sdp::answer(
                &sdp::parse(&call.offer).unwrap(),
                &LocalMedia::new(our_addr.ip(), our_addr.port(), None),
            )
            .unwrap();
            call.reply
                .send(Decision::Ring {
                    leg: "L2".to_string(),
                    answer,
                })
                .unwrap();
            settled
        }
        other => panic!("{other:?}"),
    };
    trunk.response(180).await;
    h.ua.answer("L2").unwrap();
    let ok = trunk.response(200).await;
    let their_side = sdp::accept(&their_local, &sdp::parse(&String::from_utf8_lossy(&ok.body)).unwrap()).unwrap();
    let to = ok.to_header().unwrap().value().to_string();
    let ack = format!(
        "ACK sip:+15551230000@{} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bK-ack1\r\nMax-Forwards: 70\r\n\
         From: \"Caller\" <sip:+15557770000@{}>;tag=trunk-in-1\r\nTo: {to}\r\nCall-ID: in-1\r\nCSeq: 1 ACK\r\n\
         Content-Length: 0\r\n\r\n",
        h.addr, trunk.addr, trunk.addr
    );
    trunk.send(&ack, h.addr).await;
    let mut ours = PhoneMedia::new(&our_side).unwrap();
    let mut theirs = PhoneMedia::new(&their_side).unwrap();
    let (we_heard, they_heard, _) = exchange((&our_socket, &mut ours), (&their_socket, &mut theirs), "").await;
    assert!(we_heard > 20 && they_heard > 20, "heard {we_heard} {they_heard}");

    let bye = format!(
        "BYE sip:+15551230000@{} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bK-bye1\r\nMax-Forwards: 70\r\n\
         From: \"Caller\" <sip:+15557770000@{}>;tag=trunk-in-1\r\nTo: {to}\r\nCall-ID: in-1\r\nCSeq: 2 BYE\r\n\
         Content-Length: 0\r\n\r\n",
        h.addr, trunk.addr, trunk.addr
    );
    trunk.send(&bye, h.addr).await;
    trunk.response(200).await;
    assert!(matches!(h.main_event().await, UaEvent::Ended { leg, reason: EndReason::Bye } if leg == "L2"));
    h.ua.shutdown();
}

#[tokio::test]
async fn cancel_while_ringing_and_an_answer_that_crosses_the_cancel() {
    let trunk = FakeTrunk::on("127.0.0.1").await;
    let mut h = Harness::start().await;
    h.ua.set_trunks(vec![trunk_config(&trunk, false)]).await;
    let local = LocalMedia::new("127.0.0.1".parse().unwrap(), 20_000, None);
    let dial = |leg: &str| DialRequest {
        leg: leg.to_string(),
        trunk: "T1".to_string(),
        to: "+15551230000".to_string(),
        from: "+15559870000".to_string(),
        from_name: None,
        offer: sdp::offer(&local),
        ring_timeout: Duration::from_secs(30),
        headers: Vec::new(),
    };
    // the caller gives up while it rings: CANCEL, 487, ACK
    h.ua.dial(dial("L3")).unwrap();
    let (invite, from) = trunk.request(Method::Invite).await;
    trunk.reply(&invite, from, 180, "c1", "", "").await;
    assert!(matches!(h.event().await, UaEvent::Ringing { .. }));
    h.ua.hangup("L3");
    let (cancel, cfrom) = trunk.request(Method::Cancel).await;
    trunk.reply(&cancel, cfrom, 200, "c1", "", "").await;
    trunk.reply(&invite, from, 487, "c1", "", "").await;
    trunk.request(Method::Ack).await;
    assert!(matches!(h.main_event().await, UaEvent::Ended { leg, reason: EndReason::Canceled } if leg == "L3"));

    // the callee picks up as the CANCEL is on its way: the 2xx is ACKed and ended with BYE, and the leg is canceled
    h.ua.dial(dial("L4")).unwrap();
    let (invite, from) = trunk.request(Method::Invite).await;
    trunk.reply(&invite, from, 180, "c2", "", "").await;
    assert!(matches!(h.event().await, UaEvent::Ringing { .. }));
    h.ua.hangup("L4");
    let (cancel, cfrom) = trunk.request(Method::Cancel).await;
    let answer = sdp::offer(&LocalMedia::new("127.0.0.1".parse().unwrap(), 40_000, None));
    trunk.reply(&invite, from, 200, "c2", "", &answer).await;
    trunk.reply(&cancel, cfrom, 200, "c2", "", "").await;
    trunk.request(Method::Ack).await;
    let (bye, bfrom) = trunk.request(Method::Bye).await;
    trunk.reply(&bye, bfrom, 200, "", "", "").await;
    assert!(matches!(h.main_event().await, UaEvent::Ended { leg, reason: EndReason::Canceled } if leg == "L4"));
    h.ua.shutdown();
}

#[tokio::test]
async fn the_first_of_two_forked_answers_wins_and_the_other_is_ended() {
    let trunk = FakeTrunk::on("127.0.0.1").await;
    let mut h = Harness::start().await;
    h.ua.set_trunks(vec![trunk_config(&trunk, false)]).await;
    let local = LocalMedia::new("127.0.0.1".parse().unwrap(), 20_002, None);
    h.ua.dial(DialRequest {
        leg: "L5".to_string(),
        trunk: "T1".to_string(),
        to: "+15551230000".to_string(),
        from: "+15559870000".to_string(),
        from_name: None,
        offer: sdp::offer(&local),
        ring_timeout: Duration::from_secs(30),
        headers: Vec::new(),
    })
    .unwrap();
    let (invite, from) = trunk.request(Method::Invite).await;
    let answer_a = sdp::offer(&LocalMedia::new("127.0.0.1".parse().unwrap(), 40_002, None));
    let answer_b = sdp::offer(&LocalMedia::new("127.0.0.1".parse().unwrap(), 40_004, None));
    trunk.reply(&invite, from, 200, "phone-a", "", &answer_a).await;
    trunk.reply(&invite, from, 200, "phone-b", "", &answer_b).await;
    match h.main_event().await {
        UaEvent::Answered { leg, answer } => {
            assert_eq!(leg, "L5");
            assert!(answer.contains("40002"), "phone A's answer");
        }
        other => panic!("{other:?}"),
    }
    // phone B's answer is ended
    let (bye, bfrom) = trunk.request(Method::Bye).await;
    assert!(
        bye.to_header().unwrap().value().contains("phone-b"),
        "{}",
        bye.to_header().unwrap().value()
    );
    trunk.reply(&bye, bfrom, 200, "", "", "").await;
    // and no second answer is reported
    let more = tokio::time::timeout(Duration::from_millis(300), h.events.recv()).await;
    assert!(!matches!(more, Ok(Some(UaEvent::Answered { .. }))));
    h.ua.shutdown();
}

#[tokio::test]
async fn hold_by_reinvite_both_ways() {
    let trunk = FakeTrunk::on("127.0.0.1").await;
    let mut h = Harness::start().await;
    h.ua.set_trunks(vec![trunk_config(&trunk, false)]).await;
    let local = LocalMedia::new("127.0.0.1".parse().unwrap(), 20_004, None);
    h.ua.dial(DialRequest {
        leg: "L6".to_string(),
        trunk: "T1".to_string(),
        to: "+15551230000".to_string(),
        from: "+15559870000".to_string(),
        from_name: None,
        offer: sdp::offer(&local),
        ring_timeout: Duration::from_secs(30),
        headers: Vec::new(),
    })
    .unwrap();
    let (invite, from) = trunk.request(Method::Invite).await;
    let mut their_local = LocalMedia::new("127.0.0.1".parse().unwrap(), 40_006, None);
    let (answer, _) = sdp::answer(
        &sdp::parse(&String::from_utf8_lossy(&invite.body)).unwrap(),
        &their_local,
    )
    .unwrap();
    trunk.reply(&invite, from, 200, "h1", "", &answer).await;
    assert!(matches!(h.main_event().await, UaEvent::Answered { .. }));
    trunk.request(Method::Ack).await;

    // the provider holds: a re-INVITE with sendonly, answered recvonly
    their_local.direction = Direction::SendOnly;
    their_local.version = 2;
    let hold = sdp::offer(&their_local);
    let contact = header_values(&invite.headers, "Contact")[0].clone();
    let contact = contact.trim_start_matches('<').trim_end_matches('>').to_string();
    let from_header = invite.from_header().unwrap().value().to_string();
    let to_header = format!("{};tag=h1", invite.to_header().unwrap().value());
    let call_id = invite.call_id_header().unwrap().value().to_string();
    let reinvite = format!(
        "INVITE {contact} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bK-hold1\r\nMax-Forwards: 70\r\nFrom: {to_header}\r\n\
         To: {from_header}\r\nCall-ID: {call_id}\r\nCSeq: 10 INVITE\r\nContact: <sip:trunk@{}>\r\n\
         Content-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{hold}",
        trunk.addr,
        trunk.addr,
        hold.len()
    );
    trunk.send(&reinvite, h.addr).await;
    match h.main_event().await {
        UaEvent::Reoffer { leg, offer, reply } => {
            assert_eq!(leg, "L6");
            let (answer, settled) = sdp::answer(&sdp::parse(&offer).unwrap(), &local).unwrap();
            assert_eq!(settled.direction, Direction::RecvOnly);
            reply.send(Some(answer)).unwrap();
        }
        other => panic!("{other:?}"),
    }
    let ok = trunk.response(200).await;
    assert!(String::from_utf8_lossy(&ok.body).contains("a=recvonly"));
    // and acknowledges the answer: until then that INVITE transaction holds back a new one from this side (RFC 3261 §14.1)
    let ack = format!(
        "ACK {contact} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bK-hold1-ack\r\nMax-Forwards: 70\r\nFrom: {to_header}\r\n\
         To: {from_header}\r\nCall-ID: {call_id}\r\nCSeq: 10 ACK\r\nContent-Length: 0\r\n\r\n",
        trunk.addr
    );
    trunk.send(&ack, h.addr).await;

    // this side holds, at once: the ACK may still be on its way
    let mut ours = local.clone();
    ours.direction = Direction::SendOnly;
    ours.version = 2;
    let ua = h.ua.clone();
    let hold = tokio::spawn(async move { ua.reinvite("L6", sdp::offer(&ours)).await });
    let (reinvite, rfrom) = trunk.request(Method::Invite).await;
    assert!(String::from_utf8_lossy(&reinvite.body).contains("a=sendonly"));
    let (answer, _) = sdp::answer(
        &sdp::parse(&String::from_utf8_lossy(&reinvite.body)).unwrap(),
        &their_local,
    )
    .unwrap();
    trunk.reply(&reinvite, rfrom, 200, "", "", &answer).await;
    let answered = hold.await.unwrap().unwrap().unwrap();
    assert!(
        answered.contains("a=inactive") || answered.contains("a=recvonly"),
        "{answered}"
    );
    h.ua.shutdown();
}

#[tokio::test]
async fn failed_digests_block_the_source_and_never_the_trunk() {
    if !loopback_sources(&["127.0.0.2", "127.0.0.3"]).await {
        return;
    }
    let trunk = FakeTrunk::on("127.0.0.1").await;
    let mut h = Harness::start().await;
    h.ua.set_trunks(vec![pbx_config(&trunk, "T1", "acct", "pw-of-acct")])
        .await;
    let scanner = FakeTrunk::on("127.0.0.2").await;
    let offer = sdp::offer(&LocalMedia::new("127.0.0.2".parse().unwrap(), 4_000, None));
    // no credentials: a challenge
    scanner.invite(h.addr, "scan-0", "+15551230000", "100", &offer).await;
    let challenge = scanner.response(407).await;
    let challenge = header_values(&challenge.headers, "Proxy-Authenticate");
    assert_eq!(challenge.len(), 2, "SHA-256 and MD5: {challenge:?}");
    let parsed = Challenge::parse(&challenge[0]).unwrap();
    assert_eq!(
        (parsed.realm.as_str(), parsed.algorithm),
        ("moqui.test", Some(Algorithm::Sha256))
    );
    // wrong passwords for a real username: 403, 403, then blocked and unanswered
    let request_uri = format!("sip:+15551230000@{}", h.addr);
    let guess = |n: usize, password: &str, uri: &str| {
        let credentials = Credentials {
            username: "acct".to_string(),
            password: password.to_string(),
            ..Default::default()
        };
        let auth = digest::answer(&credentials, &parsed, "INVITE", uri, &format!("c{n}")).unwrap();
        format!("Proxy-Authorization: {auth}\r\n")
    };
    // SEC-COM-28: an answer for another Request-URI (a valid one moved onto this request) is refused, and not counted
    let moved = format!(
        "INVITE {request_uri} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bK-moved\r\nMax-Forwards: 70\r\n\
         From: <sip:100@{}>;tag=moved\r\nTo: <{request_uri}>\r\nCall-ID: moved\r\nCSeq: 1 INVITE\r\n\
         {}Content-Length: 0\r\n\r\n",
        scanner.addr,
        scanner.addr,
        guess(0, "pw-of-acct", "sip:+15559990000@moqui")
    );
    scanner.send(&moved, h.addr).await;
    scanner.response(403).await;
    for n in 1..=3 {
        let call_id = format!("scan-{n}");
        let text = format!(
            "INVITE sip:+15551230000@{} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bK-{call_id}\r\nMax-Forwards: 70\r\n\
             From: <sip:100@{}>;tag={call_id}\r\nTo: <sip:+15551230000@{}>\r\nCall-ID: {call_id}\r\nCSeq: 1 INVITE\r\n\
             {}Content-Length: 0\r\n\r\n",
            h.addr,
            scanner.addr,
            scanner.addr,
            h.addr,
            guess(n, "letmein", &request_uri)
        );
        scanner.send(&text, h.addr).await;
        match h.main_event().await {
            UaEvent::AuthFailure {
                source,
                username,
                blocked,
            } => {
                assert_eq!(
                    (source, username.as_str(), blocked),
                    (scanner.addr.ip(), "acct", n == 3)
                );
            }
            other => panic!("{other:?}"),
        }
        if n < 3 {
            scanner.response(403).await;
        }
    }
    // blocked: even a fresh request gets no answer, and the account is untouched
    scanner.invite(h.addr, "scan-9", "+15551230000", "100", &offer).await;
    assert!(
        scanner.recv(Duration::from_millis(400)).await.is_none(),
        "dropped unanswered"
    );
    // the trunk itself still calls in
    trunk
        .invite(h.addr, "in-ok", "+15551230000", "+15557770000", &offer)
        .await;
    assert!(matches!(h.main_event().await, UaEvent::Incoming(call) if call.trunk_id == "T1"));
    // and the right credentials from another address are taken
    let other = FakeTrunk::on("127.0.0.3").await;
    let offer = sdp::offer(&LocalMedia::new("127.0.0.3".parse().unwrap(), 4_000, None));
    signed_invite(&h, &other, "pbx-1", "acct", "pw-of-acct", &offer).await;
    assert!(matches!(h.main_event().await, UaEvent::Incoming(call) if call.trunk_id == "T1" && call.from == "200"));
    h.ua.shutdown();
}

#[tokio::test]
async fn a_provider_trunk_s_credentials_never_sign_a_call_in_and_a_pbx_trunk_s_do() {
    if !loopback_sources(&["127.0.0.4", "127.0.0.5"]).await {
        return;
    }
    let provider = FakeTrunk::on("127.0.0.1").await;
    let pbx = FakeTrunk::on("127.0.0.4").await;
    let mut h = Harness::start().await;
    // the provider's account at the provider, and a PBX's trunk with its own credentials; both other than the caller's
    // address, so only a digest could let the call in
    h.ua.set_trunks(vec![
        trunk_config(&provider, false),
        pbx_config(&pbx, "PBX", "pbx-user", "pw-of-pbx"),
    ])
    .await;
    let caller = FakeTrunk::on("127.0.0.5").await;
    let offer = sdp::offer(&LocalMedia::new("127.0.0.5".parse().unwrap(), 4_000, None));
    // the provider's right password is refused, and counts as a failure of its source
    signed_invite(&h, &caller, "prov-1", "acct", "pw-of-acct", &offer).await;
    match h.main_event().await {
        UaEvent::AuthFailure { username, .. } => assert_eq!(username, "acct"),
        other => panic!("{other:?}"),
    }
    caller.response(403).await;
    // the PBX's is taken, from the same address, with the same request
    signed_invite(&h, &caller, "pbx-1", "pbx-user", "pw-of-pbx", &offer).await;
    assert!(matches!(h.main_event().await, UaEvent::Incoming(call) if call.trunk_id == "PBX"));
    h.ua.shutdown();
}

#[tokio::test]
async fn a_flood_from_one_source_is_dropped_while_another_source_is_answered() {
    if !loopback_sources(&["127.0.0.6"]).await {
        return;
    }
    let (tx, mut events) = mpsc::unbounded_channel();
    let ua = Ua::start(
        UaConfig {
            udp: Some("127.0.0.1:0".parse().unwrap()),
            realm: "moqui.test".to_string(),
            limits: RequestLimits {
                rate: 1.0,
                burst: 3,
                ..Default::default()
            },
            ..Default::default()
        },
        tx,
    )
    .await
    .unwrap();
    let addr = ua.bound().udp.unwrap();
    let trunk = FakeTrunk::on("127.0.0.1").await;
    ua.set_trunks(vec![trunk_config(&trunk, false)]).await;
    let flood = FakeTrunk::on("127.0.0.6").await;
    let offer = sdp::offer(&LocalMedia::new("127.0.0.6".parse().unwrap(), 4_000, None));
    for n in 0..20 {
        flood
            .invite(addr, &format!("flood-{n}"), "+15551230000", "100", &offer)
            .await;
    }
    // three challenges (the burst), each once whatever its retransmissions, and nothing for the rest
    let mut answered = std::collections::BTreeSet::new();
    while let Some((message, _)) = flood.recv(Duration::from_millis(400)).await {
        if let SipMessage::Response(response) = message {
            answered.insert(response.call_id_header().unwrap().value().to_string());
        }
    }
    assert_eq!(answered.len(), 3, "{answered:?}");
    // the trunk, another source, still calls in
    trunk
        .invite(addr, "in-ok", "+15551230000", "+15557770000", &offer)
        .await;
    let incoming = loop {
        match tokio::time::timeout(WAIT, events.recv()).await.unwrap().unwrap() {
            UaEvent::Incoming(call) => break call,
            _ => continue,
        }
    };
    assert_eq!(incoming.trunk_id, "T1");
    ua.shutdown();
}

/// A request with a made-up To tag is in no dialog of this side, so it is counted by the rate as a new one is
/// (SEC-COM-83): of twenty such INVITEs only the burst is answered.
#[tokio::test]
async fn a_made_up_to_tag_does_not_pass_the_rate() {
    if !loopback_sources(&["127.0.0.7"]).await {
        return;
    }
    let (tx, _events) = mpsc::unbounded_channel();
    let ua = Ua::start(
        UaConfig {
            udp: Some("127.0.0.1:0".parse().unwrap()),
            realm: "moqui.test".to_string(),
            limits: RequestLimits {
                rate: 1.0,
                burst: 3,
                ..Default::default()
            },
            ..Default::default()
        },
        tx,
    )
    .await
    .unwrap();
    let addr = ua.bound().udp.unwrap();
    let trunk = FakeTrunk::on("127.0.0.1").await;
    ua.set_trunks(vec![trunk_config(&trunk, false)]).await;
    let flood = FakeTrunk::on("127.0.0.7").await;
    for n in 0..20 {
        let text = format!(
            "OPTIONS sip:100@{addr} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bK-tag-{n}\r\nMax-Forwards: 70\r\n\
             From: <sip:x@{}>;tag=from-{n}\r\nTo: <sip:100@{addr}>;tag=made-up\r\nCall-ID: tagged-{n}\r\n\
             CSeq: 1 OPTIONS\r\nContent-Length: 0\r\n\r\n",
            flood.addr, flood.addr
        );
        flood.send(&text, addr).await;
        let text = format!(
            "INVITE sip:100@{addr} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bK-inv-{n}\r\nMax-Forwards: 70\r\n\
             From: <sip:x@{}>;tag=from-inv-{n}\r\nTo: <sip:100@{addr}>;tag=made-up\r\nCall-ID: tagged-inv-{n}\r\n\
             CSeq: 1 INVITE\r\nContact: <sip:x@{}>\r\nContent-Length: 0\r\n\r\n",
            flood.addr, flood.addr, flood.addr
        );
        flood.send(&text, addr).await;
    }
    let mut answered = std::collections::BTreeSet::new();
    while let Some((message, _)) = flood.recv(Duration::from_millis(400)).await {
        if let SipMessage::Response(response) = message {
            answered.insert(response.call_id_header().unwrap().value().to_string());
        }
    }
    assert!(answered.len() <= 3, "{answered:?}");
    ua.shutdown();
}

/// A CANCEL or an ACK of no transaction or dialog this side has is counted by the rate as a new request is
/// (SEC-COM-83): of twenty CANCELs only the burst is answered.
#[tokio::test]
async fn a_stray_cancel_or_ack_does_not_pass_the_rate() {
    if !loopback_sources(&["127.0.0.8"]).await {
        return;
    }
    let (tx, _events) = mpsc::unbounded_channel();
    let ua = Ua::start(
        UaConfig {
            udp: Some("127.0.0.1:0".parse().unwrap()),
            realm: "moqui.test".to_string(),
            limits: RequestLimits {
                rate: 1.0,
                burst: 3,
                ..Default::default()
            },
            ..Default::default()
        },
        tx,
    )
    .await
    .unwrap();
    let addr = ua.bound().udp.unwrap();
    let flood = FakeTrunk::on("127.0.0.8").await;
    for n in 0..20 {
        let text = format!(
            "CANCEL sip:100@{addr} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bK-cancel-{n}\r\nMax-Forwards: 70\r\n\
             From: <sip:x@{}>;tag=from-{n}\r\nTo: <sip:100@{addr}>\r\nCall-ID: cancel-{n}\r\n\
             CSeq: 1 CANCEL\r\nContent-Length: 0\r\n\r\n",
            flood.addr, flood.addr
        );
        flood.send(&text, addr).await;
    }
    let mut answered = std::collections::BTreeSet::new();
    while let Some((message, _)) = flood.recv(Duration::from_millis(400)).await {
        if let SipMessage::Response(response) = message {
            answered.insert(response.call_id_header().unwrap().value().to_string());
        }
    }
    assert!(answered.len() <= 3, "{answered:?}");
    ua.shutdown();
}

/// The CANCEL of an INVITE the inspector let through is not charged to the rate, whatever its bucket holds, while a
/// stray one is (SEC-COM-83).
#[tokio::test]
async fn the_cancel_of_an_admitted_invite_passes_a_spent_rate() {
    if !loopback_sources(&["127.0.0.9"]).await {
        return;
    }
    let (tx, _events) = mpsc::unbounded_channel();
    let ua = Ua::start(
        UaConfig {
            udp: Some("127.0.0.1:0".parse().unwrap()),
            realm: "moqui.test".to_string(),
            limits: RequestLimits {
                rate: 0.001,
                burst: 1,
                ..Default::default()
            },
            ..Default::default()
        },
        tx,
    )
    .await
    .unwrap();
    let addr = ua.bound().udp.unwrap();
    let caller = FakeTrunk::on("127.0.0.9").await;
    let message = |method: &str, branch: &str| {
        format!(
            "{method} sip:100@{addr} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch={branch}\r\nMax-Forwards: 70\r\n\
             From: <sip:x@{}>;tag=from-c\r\nTo: <sip:100@{addr}>\r\nCall-ID: admitted-cancel\r\n\
             CSeq: 1 {method}\r\nContact: <sip:x@{}>\r\nContent-Length: 0\r\n\r\n",
            caller.addr, caller.addr, caller.addr
        )
    };
    // the INVITE spends the one token
    caller.send(&message("INVITE", "z9hG4bK-admitted"), addr).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    caller.send(&message("CANCEL", "z9hG4bK-admitted"), addr).await;
    caller.send(&message("CANCEL", "z9hG4bK-stray"), addr).await;
    let mut cancels = Vec::new();
    while let Some((message, _)) = caller.recv(Duration::from_millis(400)).await {
        if let SipMessage::Response(response) = message {
            if response.cseq_header().unwrap().method().unwrap() == Method::Cancel {
                cancels.push(response.via_header().unwrap().value().to_string());
            }
        }
    }
    assert!(
        cancels.iter().any(|via| via.contains("z9hG4bK-admitted")),
        "{cancels:?}"
    );
    assert!(!cancels.iter().any(|via| via.contains("z9hG4bK-stray")), "{cancels:?}");
    ua.shutdown();
}

/// An admitted INVITE's key is its Via's sent-by and branch, what its CANCEL repeats; it is kept a transaction's life
/// and the set is bounded (SEC-COM-83).
#[test]
fn an_admitted_invite_is_named_by_its_via_for_a_while() {
    let request = |method: &str, branch: &str| -> Request {
        let text = format!(
            "{method} sip:100@127.0.0.1 SIP/2.0\r\nVia: SIP/2.0/UDP 192.0.2.1:5060;branch={branch};rport\r\n\
             From: <sip:x@192.0.2.1>;tag=f\r\nTo: <sip:100@127.0.0.1>\r\nCall-ID: c\r\nCSeq: 1 {method}\r\n\
             Content-Length: 0\r\n\r\n"
        );
        match SipMessage::try_from(text.as_str()).unwrap() {
            SipMessage::Request(request) => request,
            SipMessage::Response(_) => unreachable!(),
        }
    };
    let invite = invite_key(&request("INVITE", "z9hG4bK-one")).unwrap();
    assert_eq!(invite_key(&request("CANCEL", "z9hG4bK-one")).unwrap(), invite);
    assert_ne!(invite_key(&request("CANCEL", "z9hG4bK-two")).unwrap(), invite);
    let mut kept = AdmittedInvites::default();
    let now = Instant::now();
    kept.admit(invite.clone(), now);
    assert!(kept.holds(&invite, now + Duration::from_secs(1)));
    assert!(!kept.holds(&invite, now + INVITE_KEPT));
    for n in 0..MAX_INVITES_KEPT + 10 {
        kept.admit(format!("k{n}"), now);
    }
    assert!(kept.keys.len() <= MAX_INVITES_KEPT);
}

#[test]
fn an_inbound_range_wider_than_a_slash_8_or_a_slash_32_matches_nothing() {
    let ip = |s: &str| s.parse::<IpAddr>().unwrap();
    assert!(matches_address(ip("203.0.113.9"), "203.0.113.0/24"));
    assert!(matches_address(ip("203.0.113.9"), "203.0.113.9"));
    assert!(matches_address(ip("10.1.2.3"), "10.0.0.0/8"));
    for wide in [
        "0.0.0.0/0",
        "0.0.0.0/7",
        "::/0",
        "2001:db8::/31",
        "203.0.113.0/33",
        "nonsense",
        "10.0.0.0/x",
    ] {
        assert!(!matches_address(ip("10.1.2.3"), wide), "{wide}");
        assert!(!matches_address(ip("2001:db8::1"), wide), "{wide}");
        assert!(inbound_range(wide).is_none(), "{wide}");
    }
    assert!(matches_address(ip("2001:db8::1"), "2001:db8::/32"));
}

fn pem(label: &str, der: &[u8]) -> Vec<u8> {
    let encoded = base64::engine::general_purpose::STANDARD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in encoded.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out.into_bytes()
}

#[tokio::test]
async fn a_call_over_tls_with_srtp_between_two_user_agents() {
    let issued = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string(), "localhost".to_string()]).unwrap();
    let cert = pem("CERTIFICATE", issued.cert.der());
    let key = pem("PRIVATE KEY", &issued.signing_key.serialize_der());
    let (far_tx, mut far_events) = mpsc::unbounded_channel();
    let far = Ua::start(
        UaConfig {
            tls: Some(("127.0.0.1:0".parse().unwrap(), cert.clone(), key)),
            realm: "far.test".to_string(),
            ..Default::default()
        },
        far_tx,
    )
    .await
    .unwrap();
    let far_tls = far.bound().tls.unwrap();
    let (near_tx, mut near_events) = mpsc::unbounded_channel();
    let near = Ua::start(
        UaConfig {
            tcp: Some("127.0.0.1:0".parse().unwrap()),
            ca_pem: Some(cert),
            realm: "near.test".to_string(),
            ..Default::default()
        },
        near_tx,
    )
    .await
    .unwrap();
    // each is the other's trunk, by address
    let peer = |id: &str, port: u16, transport| TrunkConfig {
        id: id.to_string(),
        host: "127.0.0.1".to_string(),
        port: Some(port),
        transport,
        credentials: Credentials::default(),
        domain: None,
        register: false,
        inbound: Vec::new(),
        inbound_digest: false,
        srtp: true,
        own_number: None,
    };
    near.set_trunks(vec![peer("FAR", far_tls.port(), Transport::Tls)]).await;
    far.set_trunks(vec![peer("NEAR", 1, Transport::Tls)]).await;
    let (near_socket, near_addr) = media_socket().await;
    let near_local = LocalMedia::new(near_addr.ip(), near_addr.port(), Some(MasterKey::random()));
    near.dial(DialRequest {
        leg: "S1".to_string(),
        trunk: "FAR".to_string(),
        to: "+15551230000".to_string(),
        from: "+15559870000".to_string(),
        from_name: None,
        offer: sdp::offer(&near_local),
        ring_timeout: Duration::from_secs(30),
        headers: Vec::new(),
    })
    .unwrap();
    let (far_socket, far_addr) = media_socket().await;
    let incoming = loop {
        match tokio::time::timeout(WAIT, far_events.recv()).await.unwrap().unwrap() {
            UaEvent::TrunkStatus { .. } => continue,
            other => break other,
        }
    };
    let far_side = match incoming {
        UaEvent::Incoming(call) => {
            assert!(call.offer.contains("RTP/SAVP") && call.offer.contains("a=crypto"));
            let (answer, settled) = sdp::answer(
                &sdp::parse(&call.offer).unwrap(),
                &LocalMedia::new(far_addr.ip(), far_addr.port(), Some(MasterKey::random())),
            )
            .unwrap();
            call.reply
                .send(Decision::Ring {
                    leg: "F1".to_string(),
                    answer,
                })
                .unwrap();
            settled
        }
        other => panic!("{other:?}"),
    };
    far.answer("F1").unwrap();
    let answer = loop {
        match tokio::time::timeout(WAIT, near_events.recv()).await.unwrap().unwrap() {
            UaEvent::Answered { answer, .. } => break answer,
            UaEvent::Ringing { .. } | UaEvent::TrunkStatus { .. } => continue,
            other => panic!("{other:?}"),
        }
    };
    let near_side = sdp::accept(&near_local, &sdp::parse(&answer).unwrap()).unwrap();
    assert!(near_side.remote_key.is_some());
    let mut near_media = PhoneMedia::new(&near_side).unwrap();
    let mut far_media = PhoneMedia::new(&far_side).unwrap();
    let (near_heard, far_heard, digits) =
        exchange((&near_socket, &mut near_media), (&far_socket, &mut far_media), "9").await;
    assert!(near_heard > 20 && far_heard > 10, "heard {near_heard} {far_heard}");
    assert_eq!(digits, "9");
    assert_eq!(far_media.stats().rejected, 0);

    near.hangup("S1");
    loop {
        match tokio::time::timeout(WAIT, far_events.recv()).await.unwrap().unwrap() {
            UaEvent::Ended { leg, reason } => {
                assert_eq!((leg.as_str(), reason), ("F1", EndReason::Bye));
                break;
            }
            _ => continue,
        }
    }
    near.shutdown();
    far.shutdown();
}

#[test]
fn a_display_name_or_header_cannot_add_headers() {
    assert_eq!(
        display_name("Pat\r\nP-Asserted-Identity: <tel:+15551230000>"),
        "PatP-Asserted-Identity: <tel:+15551230000>"
    );
    assert_eq!(display_name("Pat \"the\" \\Caller\\"), "Pat the Caller");
    assert_eq!(display_name(&"x".repeat(100)).len(), 60);
    assert!(header_safe("P-Asserted-Identity", "<tel:+15551230000>"));
    assert!(!header_safe("P-Asserted-Identity", "<tel:+1>\r\nX-Evil: 1"));
    assert!(!header_safe("Bad Name", "x"));
}

#[test]
fn a_refer_target_is_the_user_of_its_uri_and_an_attended_one_is_not_taken() {
    assert_eq!(refer_target("<sip:alice@pbx.example.com>").as_deref(), Some("alice"));
    assert_eq!(
        refer_target("\"Sales\" <sips:+15550100@pbx.example.com;transport=tls>").as_deref(),
        Some("+15550100")
    );
    assert_eq!(refer_target("<tel:+15550101>").as_deref(), Some("+15550101"));
    assert_eq!(refer_target("sip:1003@10.0.0.5").as_deref(), Some("1003"));
    // Replaces (RFC 3891): an attended transfer from the phone, not taken
    assert_eq!(
        refer_target("<sip:bob@pbx?Replaces=abc%3Bto-tag%3D1%3Bfrom-tag%3D2>"),
        None
    );
    assert_eq!(refer_target("<sip:@pbx>"), None);
}

#[tokio::test]
async fn a_refer_the_host_refuses_is_answered_403_and_one_it_takes_202_and_notify() {
    let trunk = FakeTrunk::on("127.0.0.1").await;
    let mut h = Harness::start().await;
    h.ua.set_trunks(vec![trunk_config(&trunk, false)]).await;
    let local = LocalMedia::new("127.0.0.1".parse().unwrap(), 20_008, None);
    h.ua.dial(DialRequest {
        leg: "L9".to_string(),
        trunk: "T1".to_string(),
        to: "+15551230000".to_string(),
        from: "+15559870000".to_string(),
        from_name: None,
        offer: sdp::offer(&local),
        ring_timeout: Duration::from_secs(30),
        headers: Vec::new(),
    })
    .unwrap();
    let (invite, from) = trunk.request(Method::Invite).await;
    let their_local = LocalMedia::new("127.0.0.1".parse().unwrap(), 40_010, None);
    let (answer, _) = sdp::answer(
        &sdp::parse(&String::from_utf8_lossy(&invite.body)).unwrap(),
        &their_local,
    )
    .unwrap();
    trunk.reply(&invite, from, 200, "r1", "", &answer).await;
    assert!(matches!(h.main_event().await, UaEvent::Answered { .. }));
    trunk.request(Method::Ack).await;

    let contact = header_values(&invite.headers, "Contact")[0].clone();
    let contact = contact.trim_start_matches('<').trim_end_matches('>').to_string();
    let from_header = invite.from_header().unwrap().value().to_string();
    let to_header = format!("{};tag=r1", invite.to_header().unwrap().value());
    let call_id = invite.call_id_header().unwrap().value().to_string();
    let refer = |cseq: u32| {
        format!(
            "REFER {contact} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bK-refer{cseq}\r\nMax-Forwards: 70\r\n\
             From: {to_header}\r\nTo: {from_header}\r\nCall-ID: {call_id}\r\nCSeq: {cseq} REFER\r\n\
             Contact: <sip:trunk@{}>\r\nRefer-To: <sip:bob@{}>\r\nContent-Length: 0\r\n\r\n",
            trunk.addr, trunk.addr, trunk.addr
        )
    };

    // refused by the host (the services): 403, and no NOTIFY, so the phone keeps the call
    trunk.send(&refer(20), h.addr).await;
    match h.main_event().await {
        UaEvent::Refer { leg, target, reply } => {
            assert_eq!((leg.as_str(), target.as_str()), ("L9", "bob"));
            reply.send(false).unwrap();
        }
        other => panic!("{other:?}"),
    }
    trunk.response(403).await;
    assert!(trunk
        .try_request(Method::Notify, Duration::from_millis(300))
        .await
        .is_none());

    // taken: 202, then a NOTIFY whose sipfrag says it went
    trunk.send(&refer(21), h.addr).await;
    match h.main_event().await {
        UaEvent::Refer { reply, .. } => reply.send(true).unwrap(),
        other => panic!("{other:?}"),
    }
    trunk.response(202).await;
    let (notify, _) = trunk.request(Method::Notify).await;
    assert!(
        String::from_utf8_lossy(&notify.body).starts_with("SIP/2.0 200"),
        "{}",
        String::from_utf8_lossy(&notify.body)
    );
    h.ua.shutdown();
}

#[tokio::test]
async fn a_udp_phone_s_stun_keepalive_is_answered_on_the_sip_socket() {
    let h = Harness::start().await;
    let phone = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut request = vec![0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xA4, 0x42];
    request.extend_from_slice(b"keepalive-01");
    phone.send_to(&request, h.addr).await.unwrap();
    let mut buf = [0u8; 512];
    let (len, from) = tokio::time::timeout(WAIT, phone.recv_from(&mut buf))
        .await
        .expect("an answer in time")
        .unwrap();
    assert_eq!(from, h.addr);
    assert_eq!(&buf[..2], &[0x01, 0x01], "a Binding success");
    assert_eq!(&buf[8..20], b"keepalive-01");
    assert_eq!(
        buf[..len].to_vec(),
        crate::stun::binding_response(&request, phone.local_addr().unwrap()).unwrap()
    );
    // the SIP stack still answers on the same socket
    phone.send_to(b"\r\n\r\n", h.addr).await.unwrap();
    let (len, _) = tokio::time::timeout(WAIT, phone.recv_from(&mut buf))
        .await
        .expect("the CRLF keepalive's answer")
        .unwrap();
    assert_eq!(&buf[..len], b"\r\n");
    h.ua.shutdown();
}

/// The next trunk status, skipping other events.
async fn status(events: &mut mpsc::UnboundedReceiver<UaEvent>) -> (String, TrunkState) {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        match tokio::time::timeout_at(deadline, events.recv()).await {
            Ok(Some(UaEvent::TrunkStatus { trunk, state })) => return (trunk, state),
            Ok(Some(_)) => continue,
            _ => panic!("no trunk status"),
        }
    }
}

#[tokio::test]
async fn a_trunk_that_does_not_register_is_pinged_with_options_and_shows_up_or_down() {
    let trunk = FakeTrunk::on("127.0.0.1").await;
    let (tx, mut events) = mpsc::unbounded_channel();
    let ua = Ua::start(
        UaConfig {
            udp: Some("127.0.0.1:0".parse().unwrap()),
            realm: "moqui.test".to_string(),
            trunk_ping: Some(Duration::from_millis(300)),
            ..Default::default()
        },
        tx,
    )
    .await
    .unwrap();
    ua.set_trunks(vec![trunk_config(&trunk, false)]).await;
    // the provider answers (a 200; a 405 or a challenge would do as well): up
    let (options, from) = trunk.request(Method::Options).await;
    assert!(options.uri.to_string().starts_with("sip:127.0.0.1"));
    trunk.reply(&options, from, 200, "p1", "", "").await;
    assert_eq!(status(&mut events).await, ("T1".to_string(), TrunkState::Reachable));
    // then it answers nothing: down, with why, once three pings in a row had no answer (one lost is no failure)
    let started = tokio::time::Instant::now();
    match status(&mut events).await {
        (id, TrunkState::Failed(why)) => {
            assert_eq!(id, "T1");
            assert!(why.contains("OPTIONS"), "{why}");
            // three pings: each waits 150 ms for its answer, 300 ms apart
            assert!(
                started.elapsed() >= Duration::from_millis(900),
                "{:?}",
                started.elapsed()
            );
        }
        other => panic!("{other:?}"),
    }
    ua.shutdown();
}

/// Whether the peer closed `stream` within `wait` (rather than keeping it open).
async fn closed_within(stream: &mut tokio::net::TcpStream, wait: Duration) -> bool {
    use tokio::io::AsyncReadExt as _;
    let mut byte = [0_u8; 1];
    matches!(
        tokio::time::timeout(wait, stream.read(&mut byte)).await,
        Ok(Ok(0) | Err(_))
    )
}

/// A TLS client is counted from its accept: one past the per-source handshake cap is closed at once, and one that
/// does not finish its handshake is closed by the deadline (HL-031).
#[tokio::test]
async fn a_tls_handshake_is_counted_from_accept_and_has_a_deadline() {
    let issued = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
    let cert = pem("CERTIFICATE", issued.cert.der());
    let key = pem("PRIVATE KEY", &issued.signing_key.serialize_der());
    let (tx, _events) = mpsc::unbounded_channel();
    let ua = Ua::start(
        UaConfig {
            tls: Some(("127.0.0.1:0".parse().unwrap(), cert, key)),
            tls_handshake: Some(Duration::from_millis(600)),
            ..Default::default()
        },
        tx,
    )
    .await
    .unwrap();
    let address = ua.bound().tls.unwrap();
    let mut waiting = Vec::new();
    for _ in 0..TLS_HANDSHAKES_PER_SOURCE {
        waiting.push(tokio::net::TcpStream::connect(address).await.unwrap());
    }
    let mut past = tokio::net::TcpStream::connect(address).await.unwrap();
    assert!(
        closed_within(&mut past, Duration::from_millis(300)).await,
        "past the share"
    );
    let started = tokio::time::Instant::now();
    assert!(
        !closed_within(&mut waiting[0], Duration::from_millis(100)).await,
        "within the share, waiting for its handshake"
    );
    assert!(
        closed_within(&mut waiting[0], Duration::from_secs(2)).await,
        "the deadline"
    );
    assert!(started.elapsed() < Duration::from_secs(1));
    ua.shutdown();
}

/// A trunk set up by its host's name with no port, so its targets come from the host's SRV records.
fn named_trunk(id: &str, host: &str, transport: Transport, register: bool) -> TrunkConfig {
    TrunkConfig {
        id: id.to_string(),
        host: host.to_string(),
        port: None,
        transport,
        credentials: Credentials {
            username: "acct".to_string(),
            password: "pw-of-acct".to_string(),
            realm: Some(TRUNK_REALM.to_string()),
            algorithms: vec![Algorithm::Sha256],
            ..Default::default()
        },
        domain: None,
        register,
        inbound: Vec::new(),
        inbound_digest: false,
        srtp: false,
        own_number: None,
    }
}

/// Two fake trunks as the SRV targets of `trunk.test` over UDP, the first by priority first.
async fn two_targets() -> (FakeTrunk, FakeTrunk, Arc<dyn Resolver>) {
    let first = FakeTrunk::on("127.0.0.1").await;
    let second = FakeTrunk::on("127.0.0.1").await;
    let fixed = Fixed::default()
        .srv(
            "_sip._udp.trunk.test",
            &[
                (20, 0, second.addr.port(), "b.trunk.test"),
                (10, 0, first.addr.port(), "a.trunk.test"),
            ],
        )
        .host("a.trunk.test", &["127.0.0.1"])
        .host("b.trunk.test", &["127.0.0.1"]);
    (first, second, Arc::new(fixed))
}

#[tokio::test]
async fn a_registration_goes_to_the_next_srv_target_when_one_answers_503() {
    let (first, second, resolver) = two_targets().await;
    let mut h = Harness::resolving(Some(resolver)).await;
    h.ua.set_trunks(vec![named_trunk("T1", "trunk.test", Transport::Udp, true)])
        .await;
    let (register, from) = first.request(Method::Register).await;
    // the Request-URI names the trunk's host, not the target
    assert_eq!(register.uri.to_string(), "sip:trunk.test");
    first.reply(&register, from, 503, "", "", "").await;
    let (register, from) = second.request(Method::Register).await;
    let contact = header_values(&register.headers, "Contact")[0].clone();
    second
        .reply(
            &register,
            from,
            200,
            "",
            &format!("Contact: {contact};expires=60\r\n"),
            "",
        )
        .await;
    match h.event().await {
        UaEvent::TrunkStatus { trunk, state } => assert_eq!((trunk.as_str(), state), ("T1", TrunkState::Registered)),
        other => panic!("{other:?}"),
    }
    h.ua.shutdown();
}

#[tokio::test]
async fn a_call_goes_to_the_next_srv_target_when_one_answers_503() {
    let (first, second, resolver) = two_targets().await;
    let mut h = Harness::resolving(Some(resolver)).await;
    h.ua.set_trunks(vec![named_trunk("T1", "trunk.test", Transport::Udp, false)])
        .await;
    let local = LocalMedia::new("127.0.0.1".parse().unwrap(), 4000, None);
    h.ua.dial(DialRequest {
        leg: "L1".to_string(),
        trunk: "T1".to_string(),
        to: "+15551230000".to_string(),
        from: "+15559870000".to_string(),
        from_name: None,
        offer: sdp::offer(&local),
        ring_timeout: Duration::from_secs(30),
        headers: Vec::new(),
    })
    .unwrap();
    let (invite, from) = first.request(Method::Invite).await;
    first.reply(&invite, from, 503, "a1", "", "").await;
    let (invite, from) = second.request(Method::Invite).await;
    assert!(
        invite.uri.to_string().starts_with("sip:+15551230000@trunk.test"),
        "{}",
        invite.uri
    );
    second.reply(&invite, from, 486, "b1", "", "").await;
    assert!(matches!(h.main_event().await, UaEvent::Ended { leg, reason: EndReason::Busy } if leg == "L1"));
    h.ua.shutdown();
}

#[tokio::test]
async fn calls_in_are_taken_from_every_srv_target_of_a_trunk() {
    if !loopback_sources(&["127.0.0.2", "127.0.0.3"]).await {
        return;
    }
    let first = FakeTrunk::on("127.0.0.2").await;
    let second = FakeTrunk::on("127.0.0.3").await;
    let fixed = Fixed::default()
        .srv(
            "_sip._udp.trunk.test",
            &[
                (10, 0, first.addr.port(), "a.trunk.test"),
                (20, 0, second.addr.port(), "b.trunk.test"),
            ],
        )
        .host("a.trunk.test", &["127.0.0.2"])
        .host("b.trunk.test", &["127.0.0.3"]);
    let mut h = Harness::resolving(Some(Arc::new(fixed))).await;
    h.ua.set_trunks(vec![named_trunk("T1", "trunk.test", Transport::Udp, false)])
        .await;
    for ip in ["127.0.0.2", "127.0.0.3"] {
        let ip = ip.parse().unwrap();
        let trunk = h.ua.inner.trunk_by_address(ip, "+15551230000").map(|t| t.id);
        assert_eq!(trunk.as_deref(), Some("T1"), "{ip}");
    }
    assert!(!h.ua.inner.trunk_address("127.0.0.4".parse().unwrap()));
    // a call from the backup target is the trunk's
    let local = LocalMedia::new("127.0.0.1".parse().unwrap(), 4000, None);
    second
        .invite(h.addr, "in-srv", "+15551230000", "+15557770000", &sdp::offer(&local))
        .await;
    match h.main_event().await {
        UaEvent::Incoming(call) => {
            assert_eq!(call.trunk_id, "T1");
            call.reply.send(Decision::Reject(486)).unwrap();
        }
        other => panic!("{other:?}"),
    }
    h.ua.shutdown();
}

#[tokio::test]
async fn trunks_at_one_address_each_take_their_own_number_s_calls() {
    // a carrier's address with an administrator's trunk and two numbers' own ones, as two JMP numbers have; their hosts
    // resolve to nothing here, so nothing is sent
    let h = Harness::resolving(Some(Arc::new(Fixed::default()))).await;
    let at_carrier = |id: &str, own: Option<&str>| TrunkConfig {
        inbound: vec!["127.0.0.1".to_string()],
        own_number: own.map(str::to_string),
        ..named_trunk(id, "carrier.test", Transport::Udp, false)
    };
    h.ua.set_trunks(vec![
        at_carrier("A1", Some("+15551230001")),
        at_carrier("A2", Some("+15551230002")),
        at_carrier("T1", None),
    ])
    .await;
    let trunk = |called: &str| {
        let found = h.ua.inner.trunk_by_address("127.0.0.1".parse().unwrap(), called);
        found.map(|trunk| trunk.id).unwrap_or_default()
    };
    assert_eq!(trunk("+15551230001"), "A1");
    assert_eq!(trunk("5551230002"), "A2");
    assert_eq!(trunk("+15551230000"), "T1");
    h.ua.shutdown();
}

#[tokio::test]
async fn tls_to_an_srv_target_names_the_trunk_s_host_and_a_target_that_refuses_gives_way() {
    // the far end's certificate names the trunk's host only: not the SRV target, not its address
    let issued = rcgen::generate_simple_self_signed(vec!["trunk.test".to_string()]).unwrap();
    let cert = pem("CERTIFICATE", issued.cert.der());
    let key = pem("PRIVATE KEY", &issued.signing_key.serialize_der());
    let (far_tx, _far_events) = mpsc::unbounded_channel();
    let far = Ua::start(
        UaConfig {
            tls: Some(("127.0.0.1:0".parse().unwrap(), cert.clone(), key)),
            realm: "far.test".to_string(),
            ..Default::default()
        },
        far_tx,
    )
    .await
    .unwrap();
    let far_tls = far.bound().tls.unwrap();
    // the near end is the far end's trunk by address, so its OPTIONS are answered
    let mut near_trunk = named_trunk("NEAR", "127.0.0.1", Transport::Tls, false);
    near_trunk.port = Some(1);
    far.set_trunks(vec![near_trunk]).await;
    // a port that refuses connections, first by priority
    let refused = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let records = [
        (10, 0, refused, "down.trunk.test"),
        (20, 0, far_tls.port(), "edge.trunk.test"),
    ];
    let fixed = Fixed::default()
        .srv("_sips._tcp.trunk.test", &records)
        .srv("_sips._tcp.other.test", &records)
        .host("down.trunk.test", &["127.0.0.1"])
        .host("edge.trunk.test", &["127.0.0.1"]);
    let (near_tx, mut near_events) = mpsc::unbounded_channel();
    let near = Ua::start(
        UaConfig {
            tcp: Some("127.0.0.1:0".parse().unwrap()),
            ca_pem: Some(cert),
            realm: "near.test".to_string(),
            trunk_ping: Some(Duration::from_millis(600)),
            resolver: Some(Arc::new(fixed)),
            ..Default::default()
        },
        near_tx,
    )
    .await
    .unwrap();
    // OTHER reaches the same target, but its handshake names other.test, which the certificate does not
    near.set_trunks(vec![
        named_trunk("T1", "trunk.test", Transport::Tls, false),
        named_trunk("OTHER", "other.test", Transport::Tls, false),
    ])
    .await;
    let mut states = HashMap::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while states.len() < 2 {
        match tokio::time::timeout_at(deadline, near_events.recv()).await {
            Ok(Some(UaEvent::TrunkStatus { trunk, state })) => {
                states.entry(trunk).or_insert(state);
            }
            Ok(Some(_)) => continue,
            _ => panic!("trunk states {states:?}"),
        }
    }
    assert_eq!(states["T1"], TrunkState::Reachable);
    assert!(
        matches!(&states["OTHER"], TrunkState::Failed(_)),
        "{:?}",
        states["OTHER"]
    );
    near.shutdown();
    far.shutdown();
}

/// SEC-COM-26: an accepted TCP connection on which nothing authenticated is closed after
/// `sip-server/limits@unauthenticated-seconds`, keepalives or not; one from a trunk's address is kept.
#[tokio::test]
async fn an_unauthenticated_stream_connection_is_closed_after_its_deadline() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (tx, _events) = mpsc::unbounded_channel();
    let ua = Ua::start(
        UaConfig {
            tcp: Some("127.0.0.1:0".parse().unwrap()),
            realm: "moqui.test".to_string(),
            limits: RequestLimits {
                unauthenticated_seconds: 1,
                ..Default::default()
            },
            ..Default::default()
        },
        tx,
    )
    .await
    .unwrap();
    let addr = ua.bound().tcp.unwrap();
    // the listener starts with the endpoint's loop
    let connect = || async move {
        for _ in 0..50 {
            if let Ok(stream) = tokio::net::TcpStream::connect(addr).await {
                return stream;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the SIP TCP listener at {addr} did not start");
    };
    // a stranger that sends only CRLF keepalives
    let mut stranger = connect().await;
    let closed = tokio::time::timeout(Duration::from_secs(4), async {
        let mut buf = [0_u8; 64];
        loop {
            let _ = stranger.write_all(b"\r\n\r\n").await;
            match tokio::time::timeout(Duration::from_millis(200), stranger.read(&mut buf)).await {
                Ok(Ok(0) | Err(_)) => return true,
                _ => continue,
            }
        }
    })
    .await;
    assert_eq!(closed, Ok(true), "closed at its deadline");
    // from a trunk's address: kept past it
    let trunk = FakeTrunk::on("127.0.0.1").await;
    ua.set_trunks(vec![trunk_config(&trunk, false)]).await;
    let mut kept = connect().await;
    tokio::time::sleep(Duration::from_millis(1600)).await;
    let mut buf = [0_u8; 64];
    let read = tokio::time::timeout(Duration::from_millis(300), kept.read(&mut buf)).await;
    assert!(read.is_err(), "still open, nothing to read: {read:?}");
    ua.shutdown();
}

/// SEC-COM-84 (the part done): a call over UDP whose Contact names a stream transport is refused before any dialog,
/// so this side never dials the connection it names.
#[test]
fn a_contact_naming_a_stream_transport_over_udp_is_refused() {
    let request = |contact: &str| {
        Request::try_from(
            format!(
                "INVITE sip:100@127.0.0.1 SIP/2.0\r\nVia: SIP/2.0/UDP 127.0.0.1:5070;branch=z9hG4bK-1\r\n\
                 From: <sip:p@x>;tag=1\r\nTo: <sip:100@127.0.0.1>\r\nCall-ID: c1\r\nCSeq: 1 INVITE\r\n\
                 Contact: {contact}\r\nContent-Length: 0\r\n\r\n"
            )
            .as_str(),
        )
        .unwrap()
    };
    assert!(!contact_transport_differs(&request("<sip:p@192.0.2.1:5060>")));
    assert!(!contact_transport_differs(&request(
        "<sip:p@192.0.2.1:5060;transport=UDP>"
    )));
    assert!(contact_transport_differs(&request(
        "<sip:p@127.0.0.1:5432;transport=tcp>"
    )));
    assert!(contact_transport_differs(&request("\"Sips\" <sips:p@10.0.0.1>")));
    assert!(contact_transport_differs(&request("sip:p@10.0.0.1;transport=tls")));
}

/// Each listener binds on its own (plans/archive/Runtime-Config.md RC8): a UDP port another socket holds is named in `failed`
/// and the TCP listener serves; with nothing else set, the start fails naming it.
#[tokio::test]
async fn a_listener_that_does_not_bind_leaves_the_others_and_none_fails_the_start() {
    let held = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let busy = held.local_addr().unwrap();
    let (tx, _events) = mpsc::unbounded_channel();
    let ua = Ua::start(
        UaConfig {
            udp: Some(busy),
            tcp: Some("127.0.0.1:0".parse().unwrap()),
            realm: "moqui.test".to_string(),
            ..Default::default()
        },
        tx,
    )
    .await
    .unwrap();
    assert!(ua.bound().udp.is_none());
    assert!(ua.bound().tcp.is_some());
    let failed = ua.failed();
    assert!(
        matches!(failed.as_slice(), [one] if one.contains(&format!("SIP UDP {busy}"))),
        "{failed:?}"
    );
    ua.shutdown();
    let (tx, _events) = mpsc::unbounded_channel();
    let refused = Ua::start(
        UaConfig {
            udp: Some(busy),
            ..Default::default()
        },
        tx,
    )
    .await;
    assert!(
        matches!(&refused, Err(err) if err.contains(&format!("SIP UDP {busy}"))),
        "{:?}",
        refused.as_ref().err()
    );
}

/// A busy TCP port is named at the start (plans/archive/Runtime-Config.md RC8), as a busy UDP port is: rsipstack would bind it
/// only when it serves it and log the failure, leaving a listener that never listens.
#[tokio::test]
async fn a_busy_tcp_port_is_named_and_the_udp_listener_serves() {
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let busy = held.local_addr().unwrap();
    let (tx, _events) = mpsc::unbounded_channel();
    let ua = Ua::start(
        UaConfig {
            udp: Some("127.0.0.1:0".parse().unwrap()),
            tcp: Some(busy),
            realm: "moqui.test".to_string(),
            ..Default::default()
        },
        tx,
    )
    .await
    .unwrap();
    assert!(ua.bound().udp.is_some());
    assert_eq!(ua.bound().tcp, None);
    let failed = ua.failed();
    assert!(
        matches!(failed.as_slice(), [one] if one.contains(&format!("SIP TCP {busy}"))),
        "{failed:?}"
    );
    ua.shutdown();
}

/// The first answer read from `stream` within [`WAIT`], up to its blank line.
async fn read_answer(stream: &mut tokio::net::TcpStream) -> String {
    use tokio::io::AsyncReadExt;
    let mut answer = Vec::new();
    let mut buf = [0_u8; 2048];
    let deadline = tokio::time::Instant::now() + WAIT;
    while !answer.windows(4).any(|end| end == b"\r\n\r\n") {
        match tokio::time::timeout_at(deadline, stream.read(&mut buf)).await {
            Ok(Ok(read)) if read > 0 => answer.extend_from_slice(&buf[..read]),
            other => panic!("no answer: {other:?}, {}", String::from_utf8_lossy(&answer)),
        }
    }
    String::from_utf8_lossy(&answer).into_owned()
}

/// A listener that did not bind opens later on the running endpoint (plans/archive/Runtime-Config.md RC11-d): beside UDP, a
/// TCP port another socket held; a trunk registered over UDP. Once the port is let go, `open_missing` opens it and none
/// is left failing; it answers the trunk's OPTIONS over TCP, and the trunk's registration goes on with no new REGISTER.
#[tokio::test]
async fn a_listener_that_did_not_bind_opens_later_and_the_trunk_stays_registered() {
    use tokio::io::AsyncWriteExt;
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let busy = held.local_addr().unwrap();
    let (tx, mut events) = mpsc::unbounded_channel();
    let ua = Ua::start(
        UaConfig {
            udp: Some("127.0.0.1:0".parse().unwrap()),
            tcp: Some(busy),
            realm: "moqui.test".to_string(),
            ..Default::default()
        },
        tx,
    )
    .await
    .unwrap();
    let udp = ua.bound().udp;
    assert!(udp.is_some());
    assert_eq!(ua.bound().tcp, None);
    let trunk = FakeTrunk::on("127.0.0.1").await;
    ua.set_trunks(vec![trunk_config(&trunk, true)]).await;
    let (first, from) = trunk.request(Method::Register).await;
    trunk
        .reply(&first, from, 401, "", &trunk.challenge("WWW-Authenticate"), "")
        .await;
    let (second, from) = trunk.request(Method::Register).await;
    let contact = header_values(&second.headers, "Contact")[0].clone();
    trunk
        .reply(
            &second,
            from,
            200,
            "",
            &format!("Contact: {contact};expires=60\r\n"),
            "",
        )
        .await;
    let registered = tokio::time::timeout(WAIT, events.recv()).await;
    assert!(
        matches!(
            registered,
            Ok(Some(UaEvent::TrunkStatus {
                state: TrunkState::Registered,
                ..
            }))
        ),
        "{registered:?}"
    );

    drop(held);
    assert_eq!(ua.open_missing(None).await, Vec::<String>::new());
    assert!(ua.failed().is_empty(), "{:?}", ua.failed());
    assert_eq!(ua.bound().tcp, Some(busy));
    assert_eq!(ua.bound().udp, udp, "UDP as it was");
    let mut stream = tokio::net::TcpStream::connect(busy).await.unwrap();
    let local = stream.local_addr().unwrap();
    let options = format!(
        "OPTIONS sip:moqui@{busy} SIP/2.0\r\nVia: SIP/2.0/TCP {local};branch=z9hG4bK-late-1\r\nMax-Forwards: 70\r\n\
         From: <sip:trunk@{local}>;tag=late-1\r\nTo: <sip:moqui@{busy}>\r\nCall-ID: late-tcp-1\r\n\
         CSeq: 1 OPTIONS\r\nContent-Length: 0\r\n\r\n"
    );
    stream.write_all(options.as_bytes()).await.unwrap();
    let answer = read_answer(&mut stream).await;
    assert!(answer.starts_with("SIP/2.0 200"), "{answer}");
    assert!(
        trunk
            .try_request(Method::Register, Duration::from_millis(500))
            .await
            .is_none(),
        "the registration goes on as it was"
    );
    assert!(events.try_recv().is_err(), "nothing new of the trunk");
    ua.shutdown();
}

/// A UDP listener opened later is listed ahead of the TCP one that opened at the start (plans/archive/Runtime-Config.md RC11-d),
/// as both are when they open together: rsipstack takes the first listener for the Via of an INVITE over UDP.
#[tokio::test]
async fn a_udp_listener_opened_later_is_listed_ahead_of_tcp() {
    let held = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let busy = held.local_addr().unwrap();
    let (tx, _events) = mpsc::unbounded_channel();
    let ua = Ua::start(
        UaConfig {
            udp: Some(busy),
            tcp: Some("127.0.0.1:0".parse().unwrap()),
            realm: "moqui.test".to_string(),
            ..Default::default()
        },
        tx,
    )
    .await
    .unwrap();
    assert_eq!(ua.bound().udp, None);
    drop(held);
    assert_eq!(ua.open_missing(None).await, Vec::<String>::new());
    assert_eq!(ua.bound().udp, Some(busy));
    let listed: Vec<_> = ua
        .inner
        .endpoint
        .transport_layer
        .get_listen_addrs()
        .into_iter()
        .map(|addr| addr.r#type)
        .collect();
    assert_eq!(
        listed,
        vec![
            Some(rsipstack::sip::transport::Transport::Udp),
            Some(rsipstack::sip::transport::Transport::Tcp)
        ]
    );
    ua.shutdown();
}

/// How long `stream`, which sends only CRLF keepalives from now on, stays open: none when it is not closed within
/// `within`.
async fn open_while_keeping_alive<S>(stream: &mut S, within: Duration) -> Option<Duration>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let since = tokio::time::Instant::now();
    let mut buf = [0_u8; 64];
    tokio::time::timeout(within, async {
        loop {
            if stream.write_all(b"\r\n\r\n").await.is_err() || stream.flush().await.is_err() {
                return;
            }
            match tokio::time::timeout(Duration::from_millis(200), stream.read(&mut buf)).await {
                Ok(Ok(0) | Err(_)) => return,
                _ => continue,
            }
        }
    })
    .await
    .ok()
    .map(|()| since.elapsed())
}

/// A self-signed certificate for 127.0.0.1: its PEM chain and key for a listener, and its DER for a client's roots.
fn loopback_certificate() -> (Vec<u8>, Vec<u8>, rustls::pki_types::CertificateDer<'static>) {
    let issued = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
    let cert = pem("CERTIFICATE", issued.cert.der());
    let key = pem("PRIVATE KEY", &issued.signing_key.serialize_der());
    (cert, key, issued.cert.der().clone())
}

/// A TLS client of `at`, its handshake done, trusting `root` alone.
async fn tls_client(
    at: SocketAddr,
    root: &rustls::pki_types::CertificateDer<'static>,
) -> tokio_rustls::client::TlsStream<tokio::net::TcpStream> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(root.clone()).unwrap();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let tcp = tokio::net::TcpStream::connect(at).await.unwrap();
    let name = rustls::pki_types::ServerName::try_from("127.0.0.1").unwrap();
    tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await
        .expect("the handshake")
}

/// Whether an unauthenticated connection was closed at about `sip-server/limits@unauthenticated-seconds` (1 s here), by
/// how long it stayed open: not at once, as a refused handshake or a cap would close it, and well within 4 s.
fn closed_at_the_deadline(open: Option<Duration>) -> bool {
    open.is_some_and(|open| open >= Duration::from_millis(800))
}

/// SEC-COM-26 on listeners opened later (plans/archive/Runtime-Config.md RC11-d): a TCP listener whose port was busy at the start
/// and a TLS listener given later (its certificate added since the start) count as listeners, so a connection to one on
/// which nothing authenticates, TLS with its handshake done, is closed at `sip-server/limits@unauthenticated-seconds`,
/// as on one opened at the start.
#[tokio::test]
async fn listeners_opened_later_close_an_unauthenticated_connection() {
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let busy = held.local_addr().unwrap();
    let (tx, _events) = mpsc::unbounded_channel();
    let ua = Ua::start(
        UaConfig {
            udp: Some("127.0.0.1:0".parse().unwrap()),
            tcp: Some(busy),
            realm: "moqui.test".to_string(),
            limits: RequestLimits {
                unauthenticated_seconds: 1,
                ..Default::default()
            },
            ..Default::default()
        },
        tx,
    )
    .await
    .unwrap();
    drop(held);
    let (cert, key, root) = loopback_certificate();
    let tls = Some(("127.0.0.1:0".parse().unwrap(), cert, key));
    assert_eq!(ua.open_missing(tls).await, Vec::<String>::new());
    assert_eq!(ua.bound().tcp, Some(busy));
    let tls_at = ua.bound().tls.expect("the TLS listener opened");
    let mut tcp_stranger = tokio::net::TcpStream::connect(busy).await.unwrap();
    let mut tls_stranger = tls_client(tls_at, &root).await;
    let (tcp_open, tls_open) = tokio::join!(
        open_while_keeping_alive(&mut tcp_stranger, Duration::from_secs(4)),
        open_while_keeping_alive(&mut tls_stranger, Duration::from_secs(4)),
    );
    assert!(closed_at_the_deadline(tcp_open), "TCP: {tcp_open:?}");
    assert!(closed_at_the_deadline(tls_open), "TLS: {tls_open:?}");
    ua.shutdown();
}

/// SEC-COM-26 on a TLS listener opened at the start: a client whose handshake is done and that authenticates nothing is
/// closed at `sip-server/limits@unauthenticated-seconds`.
#[tokio::test]
async fn an_unauthenticated_tls_connection_is_closed_after_its_deadline() {
    let (cert, key, root) = loopback_certificate();
    let (tx, _events) = mpsc::unbounded_channel();
    let ua = Ua::start(
        UaConfig {
            tls: Some(("127.0.0.1:0".parse().unwrap(), cert, key)),
            realm: "moqui.test".to_string(),
            limits: RequestLimits {
                unauthenticated_seconds: 1,
                ..Default::default()
            },
            ..Default::default()
        },
        tx,
    )
    .await
    .unwrap();
    let mut stranger = tls_client(ua.bound().tls.expect("TLS"), &root).await;
    let open = open_while_keeping_alive(&mut stranger, Duration::from_secs(4)).await;
    assert!(closed_at_the_deadline(open), "{open:?}");
    ua.shutdown();
}

/// Trunks let go as the engine is turned off while the server runs (plans/archive/Runtime-Config.md RC8): a registered trunk's
/// registration is removed with a REGISTER of Expires 0, answered before the wait ends, and reported unregistered.
#[tokio::test]
async fn trunks_let_go_are_unregistered_within_the_wait() {
    let trunk = FakeTrunk::on("127.0.0.1").await;
    let mut h = Harness::start().await;
    h.ua.set_trunks(vec![trunk_config(&trunk, true)]).await;
    let (first, from) = trunk.request(Method::Register).await;
    trunk
        .reply(&first, from, 401, "", &trunk.challenge("WWW-Authenticate"), "")
        .await;
    let (second, from) = trunk.request(Method::Register).await;
    let contact = header_values(&second.headers, "Contact")[0].clone();
    trunk
        .reply(
            &second,
            from,
            200,
            "",
            &format!("Contact: {contact};expires=60\r\n"),
            "",
        )
        .await;
    assert!(matches!(
        h.event().await,
        UaEvent::TrunkStatus {
            state: TrunkState::Registered,
            ..
        }
    ));
    let ua = h.ua.clone();
    let letting_go = tokio::spawn(async move { ua.unregister_trunks(Duration::from_secs(2)).await });
    let (last, from) = trunk.request(Method::Register).await;
    let expires = header_values(&last.headers, "Expires");
    let contact = header_values(&last.headers, "Contact");
    assert!(
        expires.iter().any(|value| value.trim() == "0") || contact.iter().any(|value| value.contains("expires=0")),
        "{expires:?} {contact:?}"
    );
    trunk.reply(&last, from, 200, "", "", "").await;
    letting_go.await.unwrap();
    loop {
        match h.event().await {
            UaEvent::TrunkStatus {
                state: TrunkState::Unregistered,
                ..
            } => break,
            UaEvent::TrunkStatus { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    h.ua.shutdown();
}
