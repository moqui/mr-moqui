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
//! server send them (moqui-xmpp's mapping, then str0m's SDP): ICE and DTLS connect, and audio goes each way.

use std::net::UdpSocket;
use std::time::{Duration, Instant};

use moqui_rtc::audio::FRAME;
use moqui_xmpp::jingle::Jingle;

use super::{Driven, JingleMedia};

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
        driven
    }
}

fn socket() -> UdpSocket {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    socket
}

#[test]
fn a_jingle_offer_and_answer_connect_and_carry_audio_both_ways() {
    let (caller_socket, callee_socket) = (socket(), socket());
    let (caller_at, callee_at) = (caller_socket.local_addr().unwrap(), callee_socket.local_addr().unwrap());
    let now = Instant::now();
    let (caller, offer) = JingleMedia::offer(caller_at, caller_at, now).unwrap();
    // the offer as a session-initiate, read back as the callee reads the gateway's
    let initiate = Jingle::from_sdp(&offer, "session-initiate", "sid-1", "initiator").expect("an initiate");
    let initiate = Jingle::parse(&initiate.build());
    let offered = initiate.to_sdp().expect("an offer");
    let (callee, answer) = JingleMedia::answer(&offered, callee_at, callee_at, now).unwrap();
    // the answer as a session-accept, read back as the caller reads it
    let accept = Jingle::from_sdp(&answer, "session-accept", "sid-1", "initiator").expect("an accept");
    let accepted = Jingle::parse(&accept.build()).to_sdp().expect("an answer");
    let mut caller = End {
        socket: caller_socket,
        media: caller,
        heard: 0,
    };
    caller.media.accept_answer(&accepted).unwrap();
    let mut callee = End {
        socket: callee_socket,
        media: callee,
        heard: 0,
    };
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
}
