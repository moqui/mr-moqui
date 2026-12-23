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

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use minidom::Element;
use tokio::sync::{mpsc, oneshot};

use super::{make_room, Cmd, Handle};

fn address(last: u8) -> IpAddr {
    IpAddr::from([192, 0, 2, last])
}

fn handle(used: Instant, verifying: Option<IpAddr>) -> Handle {
    let (tx, _) = mpsc::channel(1);
    let (kept, _) = oneshot::channel();
    Handle {
        id: 0,
        tx,
        _kept: kept,
        used,
        verifying,
    }
}

fn stanza() -> Cmd {
    Cmd::Stanza(Element::bare("message", crate::ns::CLIENT), Instant::now())
}

fn verify(source: IpAddr) -> Cmd {
    let (reply, _) = oneshot::channel();
    Cmd::Verify {
        from: "ours.example".to_string(),
        id: "id".to_string(),
        key: "key".to_string(),
        source,
        reply,
    }
}

/// A stanza always gets a stream: when every place is taken, the stream unused the longest is let go.
#[test]
fn a_stanza_takes_the_place_unused_the_longest() {
    let start = Instant::now();
    let mut streams: HashMap<String, Handle> = (0..8_u64)
        .map(|n| (format!("host{n}.net"), handle(start + Duration::from_secs(n), None)))
        .collect();
    make_room(&mut streams, "new.org", &stanza(), 8).expect("room");
    assert_eq!(streams.len(), 7);
    assert!(!streams.contains_key("host0.net"));
}

/// The domains of one parent keep to a quarter of the places, whoever else has room.
#[test]
fn one_parents_domains_keep_to_their_share() {
    let start = Instant::now();
    let mut streams: HashMap<String, Handle> = (0..2_u64)
        .map(|n| {
            (
                format!("s{n}.example.org"),
                handle(start + Duration::from_secs(n), None),
            )
        })
        .collect();
    streams.insert("friend.net".to_string(), handle(start, None));
    make_room(&mut streams, "s2.example.org", &stanza(), 8).expect("room");
    assert!(streams.contains_key("friend.net") && streams.contains_key("s1.example.org"));
    assert!(!streams.contains_key("s0.example.org"));
}

/// Streams started only to verify a key are held to a share by source, and leave the others' places alone.
#[test]
fn verifying_streams_keep_to_a_share_by_source() {
    let now = Instant::now();
    // 64 places: 16 for verifying, 2 for one source or parent
    let mut streams: HashMap<String, Handle> = (0..2)
        .map(|n| (format!("host{n}.net"), handle(now, Some(address(1)))))
        .collect();
    assert!(make_room(&mut streams, "host2.net", &verify(address(1)), 64).is_err());
    make_room(&mut streams, "host2.net", &verify(address(2)), 64).expect("another source has its own share");
    make_room(&mut streams, "host2.net", &stanza(), 64).expect("a stanza always has room");
    assert_eq!(streams.len(), 2);
}
