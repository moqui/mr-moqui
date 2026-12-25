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

use super::{
    has_room, make_room, Cmd, Handle, Held, Queued, Source, Waiting, ALL_BYTES, KEPT_BYTES, LITTLE_BYTES, QUEUE_BYTES,
};
use std::sync::atomic::Ordering;
use std::sync::Arc;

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
        verifying: verifying.map(Source::from),
        starter: None,
        waiting: Waiting::default(),
    }
}

fn stanza() -> Cmd {
    Cmd::Stanza(Queued::new(Element::bare("message", crate::ns::CLIENT)))
}

fn verify(source: impl Into<Source>) -> Cmd {
    let (reply, _) = oneshot::channel();
    Cmd::Verify {
        from: "ours.example".to_string(),
        id: "id".to_string(),
        key: "key".to_string(),
        source: source.into(),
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

/// A JID of ours that had a quarter of the streams started keeps to them, once every place is taken.
#[test]
fn one_senders_streams_keep_to_their_share() {
    let start = Instant::now();
    let mut streams: HashMap<String, Handle> = (0..8_u64)
        .map(|n| (format!("host{n}.net"), handle(start + Duration::from_secs(n), None)))
        .collect();
    for n in [4, 5] {
        streams.get_mut(&format!("host{n}.net")).unwrap().starter = Some("ann@ours.example".to_string());
    }
    let from = |jid: &str| {
        let mut message = Element::bare("message", crate::ns::CLIENT);
        crate::session::xml::set_attr(&mut message, "from", jid);
        Cmd::Stanza(Queued::new(message))
    };
    make_room(&mut streams, "new.org", &from("ann@ours.example/phone"), 8).expect("room");
    assert!(streams.contains_key("host0.net") && !streams.contains_key("host4.net"));
    streams.insert("new.org".to_string(), handle(start + Duration::from_secs(9), None));
    make_room(&mut streams, "other.org", &from("bob@ours.example/phone"), 8).expect("room");
    assert!(
        !streams.contains_key("host0.net"),
        "another's is the one unused the longest"
    );
}

/// The memory of a waiting stanza counts for its domain and for all until it is gone.
#[test]
fn a_waiting_stanzas_memory_counts_until_it_is_gone() {
    let (domain, all) = (Waiting::default(), Waiting::default());
    let held = |bytes: usize| Held::new(bytes, [Arc::clone(&domain), Arc::clone(&all)]);
    let (one, two) = (held(100), held(50));
    assert_eq!(
        (domain.load(Ordering::Relaxed), all.load(Ordering::Relaxed)),
        (150, 150)
    );
    drop(one);
    assert_eq!(all.load(Ordering::Relaxed), 50);
    drop(two);
    assert_eq!(domain.load(Ordering::Relaxed), 0);
}

/// The servers behind a trusted load balancer are not one source; what verifies has its share all the same.
#[test]
fn the_servers_behind_a_balancer_are_not_one_source() {
    let now = Instant::now();
    let mut streams: HashMap<String, Handle> = HashMap::new();
    for n in 0..16 {
        let domain = format!("host{n}.net");
        make_room(&mut streams, &domain, &verify(Source::Many), 64).expect("a place");
        let mut started = handle(now, None);
        started.verifying = Some(Source::Many);
        streams.insert(domain, started);
    }
    assert!(make_room(&mut streams, "host16.net", &verify(Source::Many), 64).is_err());
}

/// While servers that take nothing have what may wait, one with little waiting still has room.
#[test]
fn a_domain_with_little_waiting_has_room_left_by_the_others() {
    let busy = ALL_BYTES - KEPT_BYTES;
    assert!(has_room(LITTLE_BYTES, busy - 1_000, 1_000));
    assert!(!has_room(LITTLE_BYTES, busy, 1_000));
    assert!(has_room(0, busy, 1_000) && has_room(LITTLE_BYTES - 1_000, ALL_BYTES - 1_000, 1_000));
    assert!(!has_room(0, ALL_BYTES, 1_000));
    assert!(!has_room(QUEUE_BYTES, 0, 1));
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
