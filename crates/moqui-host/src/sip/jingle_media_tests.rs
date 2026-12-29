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

//! Two Jingle sessions over loopback, their offer and answer through the Jingle elements as the gateway and this
//! server send them (moqui-xmpp's mapping, then str0m's SDP): ICE and DTLS connect, audio and digits (RFC 4733) go each
//! way; and a server-reflexive candidate is offered beside the host one.

use std::net::UdpSocket;
use std::time::{Duration, Instant};

use moqui_rtc::audio::FRAME;
use moqui_xmpp::jingle::Jingle;

use super::{Driven, JingleMedia, Remotes, CANDIDATES_MAX};

/// A 440 Hz tone, the frame of tick `tick`.
fn tone(tick: usize) -> Vec<i16> {
    (0..FRAME)
        .map(|n| {
            let t = (tick * FRAME + n) as f64 / 48_000.0;
            ((t * 440.0 * std::f64::consts::TAU).sin() * 8000.0) as i16
        })
        .collect()
}

struct End {
    socket: UdpSocket,
    media: JingleMedia,
    heard: usize,
    digits: String,
}

impl End {
    fn turn(&mut self, tick: usize) -> Driven {
        let mut buf = [0u8; 2048];
        while let Ok((len, from)) = self.socket.recv_from(&mut buf) {
            self.media.receive(from, &buf[..len], Instant::now());
        }
        let socket = &self.socket;
        let driven = self.media.drive(Instant::now(), |to, datagram| {
            let _ = socket.send_to(datagram, to);
        });
        self.media.send(&tone(tick), Instant::now());
        let mut pcm = Vec::new();
        if self.media.pull(&mut pcm) {
            assert_eq!(pcm.len(), FRAME);
            self.heard += 1;
        }
        while let Some(digit) = self.media.take_digit() {
            self.digits.push(digit);
        }
        driven
    }
}

fn socket() -> UdpSocket {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    socket
}

/// A caller and a callee whose offer and answer went through Jingle elements.
fn connected_pair() -> (End, End) {
    let (caller_socket, callee_socket) = (socket(), socket());
    let (caller_at, callee_at) = (caller_socket.local_addr().unwrap(), callee_socket.local_addr().unwrap());
    let now = Instant::now();
    let (caller, offer) = JingleMedia::offer(caller_at, None, caller_at, now).unwrap();
    // the offer as a session-initiate, read back as the callee reads the gateway's
    let initiate = Jingle::from_sdp(&offer, "session-initiate", "sid-1", "initiator").expect("an initiate");
    let initiate = Jingle::parse(&initiate.build());
    let offered = initiate.to_sdp().expect("an offer");
    assert!(
        offered.contains("telephone-event"),
        "the offer names telephone events: {offered}"
    );
    let (callee, answer) = JingleMedia::answer(&offered, callee_at, None, callee_at, now).unwrap();
    // the answer as a session-accept, read back as the caller reads it
    let accept = Jingle::from_sdp(&answer, "session-accept", "sid-1", "initiator").expect("an accept");
    let accepted = Jingle::parse(&accept.build()).to_sdp().expect("an answer");
    let mut caller = End {
        socket: caller_socket,
        media: caller,
        heard: 0,
        digits: String::new(),
    };
    caller.media.accept_answer(&accepted).unwrap();
    let callee = End {
        socket: callee_socket,
        media: callee,
        heard: 0,
        digits: String::new(),
    };
    (caller, callee)
}

#[test]
fn a_jingle_offer_and_answer_connect_and_carry_audio_and_digits_both_ways() {
    let (mut caller, mut callee) = connected_pair();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut tick = 0;
    while (caller.heard < 10 || callee.heard < 10) && Instant::now() < deadline {
        assert_eq!(caller.turn(tick), Driven::Running);
        assert_eq!(callee.turn(tick), Driven::Running);
        tick += 1;
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        caller.heard >= 10 && callee.heard >= 10,
        "heard {} and {} frames",
        caller.heard,
        callee.heard
    );
    // a voicemail PIN one way, a menu's key the other: each digit once
    caller.media.send_digits("5#x");
    callee.media.send_digits("1");
    let deadline = Instant::now() + Duration::from_secs(5);
    while (callee.digits.len() < 2 || caller.digits.is_empty()) && Instant::now() < deadline {
        caller.turn(tick);
        callee.turn(tick);
        tick += 1;
        std::thread::sleep(Duration::from_millis(10));
    }
    // the reports of a digit after its first are not more digits
    for _ in 0..30 {
        caller.turn(tick);
        callee.turn(tick);
        tick += 1;
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(callee.digits, "5#", "the caller's digits, x left out");
    assert_eq!(caller.digits, "1");
}

#[test]
fn a_server_reflexive_address_is_offered_beside_the_host_one() {
    let socket = socket();
    let at = socket.local_addr().unwrap();
    let mapped: std::net::SocketAddr = "203.0.113.9:40000".parse().unwrap();
    let (_, offer) = JingleMedia::offer(at, Some(mapped), at, Instant::now()).unwrap();
    assert!(offer.contains("typ host"), "{offer}");
    assert!(offer.contains("203.0.113.9 40000 typ srflx"), "{offer}");
    let (_, plain) = JingleMedia::offer(at, None, at, Instant::now()).unwrap();
    assert!(!plain.contains("srflx"));
}

/// The far end's candidates: those a phone can be at, of the first SDP and those told later alike, up to as many as a
/// leg checks; one told twice counts once.
#[test]
fn a_leg_takes_the_candidates_a_phone_can_be_at_up_to_its_most() {
    let line = |address: &str, port: usize| format!("candidate:1 1 udp 2130706431 {address} {port} typ host");
    let mut remotes = Remotes::new("198.51.100.1:20000".parse().unwrap());
    let sdp = format!(
        "m=audio 9 UDP/TLS/RTP/SAVPF 0\r\na={}\r\na={}\r\na=mid:0\r\n",
        line("192.168.1.20", 40_000),
        line("127.0.0.1", 5_432)
    );
    let kept = remotes.of_sdp(&sdp);
    assert!(kept.contains("192.168.1.20") && !kept.contains("127.0.0.1"), "{kept}");
    assert!(kept.starts_with("m=audio") && kept.ends_with("a=mid:0\r\n"), "{kept}");
    assert!(remotes.take(&line("169.254.169.254", 80)).is_none());
    // RTCP's component and the other address family are none a leg uses, and count for nothing
    for n in 0..CANDIDATES_MAX {
        let rtcp = format!("candidate:1 2 udp 2130706430 203.0.113.5 {} typ host", 41_000 + n);
        assert!(remotes.take(&rtcp).is_none());
        assert!(remotes.take(&line("2001:db8::5", 41_000 + n)).is_none());
    }
    for n in 1..CANDIDATES_MAX {
        assert!(remotes.take(&line("203.0.113.5", 40_000 + n)).is_some());
    }
    assert!(remotes.take(&line("203.0.113.5", 50_000)).is_none());
    assert!(remotes.take(&line("192.168.1.20", 40_000)).is_some());
}
