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

//! The TURN settings, split into what a server is started for and what it takes in place (plans/archive/Runtime-Config.md RC8),
//! the bounds of its TCP connections on a real port, and each listener opened on its own.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use super::{public_ip_of, settings, start, StreamLimits};

/// The TURN settings of `pairs`, with the switch on unless they set it.
fn of(pairs: &[(&str, &str)]) -> Result<Option<(super::TurnBind, super::TurnLive)>, String> {
    let mut map: HashMap<String, String> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    map.entry("media-server/turn-server@enabled".to_string())
        .or_insert_with(|| "true".to_string());
    let property = move |name: &str| map.get(name).cloned().unwrap_or_default();
    settings(
        &property,
        "127.0.0.1:10000".parse().unwrap(),
        "203.0.113.5:10000".parse().unwrap(),
    )
}

/// TURN is on by its switch (plans/archive/Runtime-Config.md §3.2): off whatever its ports; on with none of them it does not
/// start, naming them; on, it needs a secret.
#[test]
fn turn_is_off_without_a_listener_and_needs_a_secret() {
    assert!(of(&[
        ("media-server/turn-server@enabled", "false"),
        ("media-server/turn-server@port", "3478")
    ])
    .unwrap()
    .is_none());
    let none = of(&[]).unwrap_err();
    assert!(none.contains("media-server/turn-server@enabled"), "{none}");
    assert!(of(&[("media-server/turn-server@port", "3478")]).is_err());
    let (s, live) = of(&[
        ("media-server/turn-server@port", "3478"),
        ("media-server/turn-server@auth-secret", "s3cret"),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(s.public_host, "203.0.113.5");
    assert_eq!(s.relay_ports, (49152, 65535));
    assert_eq!(
        live.allowed_peers,
        vec!["203.0.113.5:10000".parse().unwrap(), "127.0.0.1:10000".parse().unwrap()]
    );
    assert!(!format!("{s:?}").contains("s3cret"), "the secret is never shown");
    // another media node by address alone is on the media port, or as given
    let (_, live) = of(&[
        ("media-server/turn-server@port", "3478"),
        ("media-server/turn-server@auth-secret", "s3cret"),
        (
            "media-server/turn-server@allowed-peers",
            "198.51.100.7, 198.51.100.8:11000",
        ),
    ])
    .unwrap()
    .unwrap();
    assert!(live.allowed_peers.contains(&"198.51.100.7:10000".parse().unwrap()));
    assert!(live.allowed_peers.contains(&"198.51.100.8:11000".parse().unwrap()));
}

/// What a server is started for and what it takes in place are apart (plans/archive/Runtime-Config.md RC8): the caps and the
/// relay peers change only the in-place half, the public host and the secret only the bind.
#[test]
fn the_caps_and_peers_apply_in_place_and_the_realm_and_secret_bind_again() {
    let base = [
        ("media-server/turn-server@port", "3478"),
        ("media-server/turn-server@auth-secret", "s3cret"),
    ];
    let (bind, live) = of(&base).unwrap().unwrap();
    let (capped_bind, capped) = of(&[
        base[0],
        base[1],
        ("media-server/turn-server@max-kbps", "800"),
        ("media-server/turn-server@max-allocations", "20"),
        ("media-server/turn-server@allowed-peers", "198.51.100.7"),
    ])
    .unwrap()
    .unwrap();
    assert_eq!(capped_bind, bind);
    assert_ne!(capped, live);
    assert_eq!((capped.max_kbps, capped.max_allocations), (800, 20));
    let (named, named_live) = of(&[
        base[0],
        base[1],
        ("media-server/turn-server@public-host", "turn.example.com"),
    ])
    .unwrap()
    .unwrap();
    assert_ne!(named, bind);
    assert_eq!(named.public_host, "turn.example.com");
    assert_eq!(named_live.allowed_peers, live.allowed_peers);
    let (other_secret, _) = of(&[base[0], ("media-server/turn-server@auth-secret", "another")])
        .unwrap()
        .unwrap();
    assert_ne!(other_secret, bind);
}

#[test]
fn a_bad_range_or_address_is_an_error() {
    let base = [
        ("media-server/turn-server@port", "3478"),
        ("media-server/turn-server@auth-secret", "s3cret"),
    ];
    assert!(of(&[
        base[0],
        base[1],
        ("media-server/turn-server@relay-ports", "60000-50000")
    ])
    .is_err());
    assert!(of(&[base[0], ("media-server/turn-server@auth-secret", "CHANGEME")]).is_err());
    // a port, a 443 address or a relay peer that is not one is named and left out, the others in force
    let (bind, live) = of(&[
        base[0],
        base[1],
        ("media-server/turn-server@tls443-host", "not an address"),
        ("media-server/turn-server@tls-port", "five"),
        ("media-server/turn-server@allowed-peers", "nope"),
    ])
    .unwrap()
    .unwrap();
    assert_eq!((bind.port, bind.tls_port, bind.tls443), (Some(3478), None, None));
    assert_eq!(live.problems.len(), 3, "{:?}", live.problems);
    assert!(
        live.problems.iter().any(|p| p.contains("tls-port five")),
        "{:?}",
        live.problems
    );
    // with no port that is one, it does not start, naming them
    let none = of(&[("media-server/turn-server@port", "x"), base[1]]).unwrap_err();
    assert!(none.contains("media-server/turn-server@port x"), "{none}");
}

/// Whether the server closed `stream` within `wait`, rather than keeping it open.
fn closed_within(stream: &mut TcpStream, wait: Duration) -> bool {
    stream.set_read_timeout(Some(wait)).unwrap();
    let mut buf = [0_u8; 512];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => return true,
            // an answer to a message it sent; read on
            Ok(_) => {}
            Err(err) => {
                return !matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                )
            }
        }
    }
}

/// A STUN Binding request, a whole TURN message.
fn binding_request() -> Vec<u8> {
    let mut message = vec![0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xa4, 0x42];
    message.extend_from_slice(&[7; 12]);
    message
}

/// One connection past the per-source share is closed at once; one that sends no message is closed by the handshake
/// deadline; one that sent a message and then nothing by the idle deadline (HL-031).
#[test]
fn tcp_connections_are_capped_per_source_and_closed_by_their_deadlines() {
    let (mut s, live) = of(&[
        ("media-server/turn-server@port", "0"),
        ("media-server/turn-server@host", "127.0.0.1"),
        ("media-server/turn-server@auth-secret", "s3cret"),
    ])
    .unwrap()
    .unwrap();
    s.limits = StreamLimits {
        max_connections: 8,
        per_source: 2,
        handshake: Duration::from_millis(500),
        allocate: Duration::from_secs(5),
        max_unproven: 8,
        unproven_per_source: 2,
        idle: Duration::from_millis(900),
        max_queued: 4,
    };
    let runtime = std::env::temp_dir();
    let (node, failed) = start(&runtime, &s, &live).unwrap();
    assert!(failed.is_empty(), "{failed:?}");
    let address = node.bound().tcp.unwrap();
    let mut silent = TcpStream::connect(address).unwrap();
    let mut spoke = TcpStream::connect(address).unwrap();
    spoke.write_all(&binding_request()).unwrap();
    let mut past = TcpStream::connect(address).unwrap();
    let started = Instant::now();
    assert!(closed_within(&mut past, Duration::from_millis(300)), "past the share");
    assert!(
        closed_within(&mut silent, Duration::from_secs(2)),
        "the handshake deadline"
    );
    assert!(
        !closed_within(&mut spoke, Duration::from_millis(100)),
        "a message was its handshake"
    );
    assert!(closed_within(&mut spoke, Duration::from_secs(2)), "the idle deadline");
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_millis(800) && elapsed < Duration::from_secs(2),
        "{elapsed:?}"
    );
    drop(node);
}

/// A client the server allocated a relay keeps its connection past the time it had for that, idle in between.
#[test]
fn a_connection_with_a_relay_stays_open_past_the_deadline_for_one() {
    use turn_client_proto::api::{Transmit, TurnClientApi, TurnConfig, TurnEvent};
    use turn_client_proto::types::{TransportType, TurnCredentials};
    let (mut s, live) = of(&[
        ("media-server/turn-server@port", "0"),
        ("media-server/turn-server@host", "127.0.0.1"),
        ("media-server/turn-server@auth-secret", "s3cret"),
    ])
    .unwrap()
    .unwrap();
    s.limits.allocate = Duration::from_millis(700);
    let (node, _) = start(&std::env::temp_dir(), &s, &live).unwrap();
    let server = node.bound().tcp.unwrap();
    let mut stream = TcpStream::connect(server).unwrap();
    stream.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
    let local = stream.local_addr().unwrap();
    let in_an_hour = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3_600;
    let (username, password) = moqui_rtc::turn::credential(b"s3cret", "leg-1", in_an_hour);
    let mut config = TurnConfig::new(TurnCredentials::new(&username, &password));
    config.set_anonymous_username(turn_client_proto::stun::auth::Feature::Disabled);
    let mut client = turn_client_proto::tcp::TurnClientTcp::allocate(local, server, config);
    let began = Instant::now();
    let now = || turn_client_proto::types::Instant::from_nanos(began.elapsed().as_nanos() as i64);
    let mut buf = [0_u8; 2_048];
    let mut allocated = false;
    while !allocated {
        assert!(began.elapsed() < Duration::from_millis(600), "allocated in time");
        let _ = client.poll(now());
        while let Some(transmit) = client.poll_transmit(now()) {
            stream.write_all(transmit.data.as_ref()).unwrap();
        }
        if let Ok(n) = stream.read(&mut buf) {
            let transmit = Transmit {
                data: &buf[..n],
                transport: TransportType::Tcp,
                from: server,
                to: local,
            };
            let _ = client.recv(transmit, now());
        }
        while let Some(event) = client.poll_event() {
            allocated |= matches!(event, TurnEvent::AllocationCreated(..));
        }
    }
    assert!(!closed_within(&mut stream, Duration::from_secs(1)));
    drop(node);
}

/// An Allocate request over TCP is answered on its connection (its 401, with no credential), and stopping the TURN
/// node closes its open connections, one that spoke and one that did not, long before their deadlines, and its
/// listener with them (HL-031).
#[test]
fn a_stop_closes_open_connections() {
    let (mut s, live) = of(&[
        ("media-server/turn-server@port", "0"),
        ("media-server/turn-server@host", "127.0.0.1"),
        ("media-server/turn-server@auth-secret", "s3cret"),
    ])
    .unwrap()
    .unwrap();
    s.limits.handshake = Duration::from_secs(30);
    let runtime = std::env::temp_dir();
    let (node, _) = start(&runtime, &s, &live).unwrap();
    let address = node.bound().tcp.unwrap();
    let mut spoke = TcpStream::connect(address).unwrap();
    // an Allocate request with REQUESTED-TRANSPORT UDP and no credential
    let mut allocate = vec![0x00, 0x03, 0x00, 0x08, 0x21, 0x12, 0xa4, 0x42];
    allocate.extend_from_slice(&[9; 12]);
    allocate.extend_from_slice(&[0x00, 0x19, 0x00, 0x04, 17, 0, 0, 0]);
    spoke.write_all(&allocate).unwrap();
    // the server's answer comes back on the connection: an Allocate error response
    spoke.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut answer = [0_u8; 20];
    spoke.read_exact(&mut answer).unwrap();
    assert_eq!(answer[..2], [0x01, 0x13], "{answer:?}");
    let mut silent = TcpStream::connect(address).unwrap();
    assert!(
        !closed_within(&mut spoke, Duration::from_millis(200)),
        "open while the node runs"
    );
    let started = Instant::now();
    drop(node);
    assert!(closed_within(&mut spoke, Duration::from_secs(2)), "the one that spoke");
    assert!(closed_within(&mut silent, Duration::from_secs(2)), "the silent one");
    assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    assert!(TcpStream::connect(address).is_err(), "the listener closed");
}

/// Each listener opens on its own (plans/archive/Runtime-Config.md RC8): a TCP port another socket holds is named and the UDP
/// listener of the same port opens; once it is let go, the same server opens it, its UDP listener as it was; with every
/// listener held, the start fails naming them.
#[test]
fn a_listener_that_does_not_bind_is_named_and_opened_later_on_the_same_server() {
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = held.local_addr().unwrap().port();
    let (s, live) = of(&[
        ("media-server/turn-server@port", &port.to_string()),
        ("media-server/turn-server@host", "127.0.0.1"),
        ("media-server/turn-server@auth-secret", "s3cret"),
    ])
    .unwrap()
    .unwrap();
    let runtime = std::env::temp_dir();
    let (node, failed) = start(&runtime, &s, &live).unwrap();
    assert!(
        matches!(failed.as_slice(), [one] if one.contains("(TCP) did not bind")),
        "{failed:?}"
    );
    let udp = node.bound().udp.expect("the UDP listener opened");
    assert!(node.bound().tcp.is_none());
    assert!(node.takes_over(&s));
    drop(held);
    assert!(node.open_missing().is_empty());
    assert_eq!(node.bound().udp, Some(udp), "the UDP listener as it was");
    assert_eq!(node.bound().tcp.map(|at| at.port()), Some(port));
    assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());
    node.shut();
    assert!(!node.takes_over(&s), "a server shut is taken over by none");
    // every listener held: no server
    let udp_held = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let busy = udp_held.local_addr().unwrap().port();
    let tcp_held = std::net::TcpListener::bind(("127.0.0.1", busy));
    if let Ok(_tcp_held) = tcp_held {
        let (s, live) = of(&[
            ("media-server/turn-server@port", &busy.to_string()),
            ("media-server/turn-server@host", "127.0.0.1"),
            ("media-server/turn-server@auth-secret", "s3cret"),
        ])
        .unwrap()
        .unwrap();
        let refused = start(&runtime, &s, &live).err().expect("no listener opened");
        assert!(
            refused.contains("(UDP) did not bind") && refused.contains("(TCP) did not bind"),
            "{refused}"
        );
    }
}

/// A public host that is a name is compared as written, never as resolved (plans/archive/Runtime-Config.md RC8): two reads of
/// the settings give the same bind whatever the name resolves to at each, so a lookup that answers another address, or
/// none for a moment, starts no new server; the address relays are reported at is looked up as the server starts, the
/// media node's when the name does not resolve.
#[test]
fn a_public_host_name_is_compared_as_written_and_resolved_at_the_start() {
    let named = [
        ("media-server/turn-server@port", "3478"),
        ("media-server/turn-server@auth-secret", "s3cret"),
        ("media-server/turn-server@public-host", "turn.example.invalid"),
    ];
    let (first, first_live) = of(&named).unwrap().unwrap();
    let (second, second_live) = of(&named).unwrap().unwrap();
    assert_eq!(first, second);
    assert_eq!(first_live, second_live);
    assert_eq!(first.public_host, "turn.example.invalid");
    assert_eq!(
        first_live.fallback_ip,
        "203.0.113.5".parse::<std::net::IpAddr>().unwrap()
    );
    let one = |_: &str| Some("198.51.100.1".parse().unwrap());
    let other = |_: &str| Some("198.51.100.2".parse().unwrap());
    let none = |_: &str| None;
    assert_eq!(
        public_ip_of(&first.public_host, &one),
        Some("198.51.100.1".parse().unwrap())
    );
    assert_eq!(
        public_ip_of(&first.public_host, &other),
        Some("198.51.100.2".parse().unwrap())
    );
    assert_eq!(public_ip_of(&first.public_host, &none), None);
    assert_eq!(
        public_ip_of("192.0.2.9", &none),
        Some("192.0.2.9".parse().unwrap()),
        "an address is itself, with no lookup"
    );
}
