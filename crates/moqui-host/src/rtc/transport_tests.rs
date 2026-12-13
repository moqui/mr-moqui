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

//! The two transports: the channel pair and a WebSocket over loopback carry text and binary in order, and each end
//! sees the other close.

use std::net::TcpListener;
use std::time::Instant;

use super::*;

/// The next message of `transport`, polling up to a second.
fn next(transport: &mut dyn Transport) -> Received {
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        match transport.try_recv() {
            Received::Empty if Instant::now() < until => std::thread::sleep(Duration::from_millis(2)),
            other => return other,
        }
    }
}

fn round_trip(a: &mut dyn Transport, b: &mut dyn Transport) {
    a.send(Msg::Text("{\"type\":\"say\"}".to_string())).expect("sent");
    a.send(Msg::Binary(vec![0, 1, 2])).expect("sent");
    a.flush().expect("flushed");
    assert_eq!(next(b), Received::Msg(Msg::Text("{\"type\":\"say\"}".to_string())));
    assert_eq!(next(b), Received::Msg(Msg::Binary(vec![0, 1, 2])));
    assert_eq!(b.try_recv(), Received::Empty);
    b.send(Msg::Binary(vec![0, 9])).expect("sent");
    b.flush().expect("flushed");
    assert_eq!(next(a), Received::Msg(Msg::Binary(vec![0, 9])));
    a.close();
    assert_eq!(next(b), Received::Closed);
}

#[test]
fn a_channel_pair_carries_messages_in_order_and_closes() {
    let (mut a, mut b) = pair();
    round_trip(&mut a, &mut b);
    assert_eq!(a.send(Msg::Text("late".to_string())), Err(Closed));
    assert_eq!(a.flush(), Err(Closed));
}

#[test]
fn a_websocket_carries_messages_in_order_and_closes() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bound");
    let url = format!("ws://{}/bridge", listener.local_addr().expect("an address"));
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accepted");
        WsTransport::over(tungstenite::accept(stream).expect("a handshake")).expect("non-blocking")
    });
    let mut client = WsTransport::connect(&url, Some("Bearer t".to_string())).expect("connected");
    let mut worker = server.join().expect("the server side");
    round_trip(&mut client, &mut worker);
    assert_eq!(
        WsTransport::connect("ws://127.0.0.1:1/x", None).err(),
        Some("unreachable")
    );
}
