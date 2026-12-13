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

use std::net::IpAddr;
use std::time::Duration;

use super::{group_of, Slots};
use crate::api::Limits;

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn a_group_is_an_ipv4_address_or_an_ipv6_slash_64() {
    assert_eq!(group_of(ip("10.0.0.1")), ip("10.0.0.1"));
    assert_eq!(group_of(ip("::ffff:10.0.0.1")), ip("10.0.0.1"));
    assert_eq!(
        group_of(ip("2001:db8:1:2:aaaa::1")),
        group_of(ip("2001:db8:1:2:bbbb::9"))
    );
    assert_ne!(group_of(ip("2001:db8:1:2::1")), group_of(ip("2001:db8:1:3::1")));
    // a NAT64 peer is the IPv4 address it carries; a link-local one is its own
    assert_eq!(group_of(ip("64:ff9b::a00:1")), ip("10.0.0.1"));
    assert_ne!(group_of(ip("fe80::1")), group_of(ip("fe80::2")));
    assert_ne!(group_of(ip("64:ff9b:1::a00:1")), group_of(ip("64:ff9b:1::a00:2")));
    assert_eq!(group_of(ip("64:ff9b:1::a00:1")), ip("64:ff9b:1::a00:1"));
}

#[test]
fn the_share_is_of_the_pool_pending_connections_can_hold_and_a_keyed_group_keeps_its_burst() {
    let slots = Slots::new(&Limits {
        connections: 8,
        pending_grace: Duration::from_secs(60),
        ..Limits::default()
    });
    // a keyed client holds half the slots
    let keyed: Vec<_> = (0..4).map(|_| slots.take(ip("10.0.0.9")).unwrap()).collect();
    for slot in &keyed {
        slot.admit();
    }
    // one attacker address fills the pool of 4
    let attacker: Vec<_> = (0..4).map(|_| slots.take(ip("10.0.0.1")).unwrap()).collect();
    // the keyed client's new connections, each passing its key: the attacker's go (over its share of the pool, and
    // the keyed group showed a key), the keyed group's never
    let burst: Vec<_> = (0..4)
        .map(|_| {
            let slot = slots.take(ip("10.0.0.9")).unwrap();
            slot.admit();
            slot
        })
        .collect();
    assert!(attacker.iter().all(|slot| slot.evicted()));
    // a young pending connection of the keyed group is not evicted at once for a newcomer of another group
    let mut burst = burst;
    drop(burst.remove(0));
    let pending = slots.take(ip("10.0.0.9")).unwrap();
    let churned: Vec<_> = (0..5).filter_map(|_| slots.take(ip("10.0.0.1"))).collect();
    assert!(churned.is_empty() && !pending.evicted() && keyed.iter().all(|slot| !slot.evicted()));
    drop(churned);
}

#[test]
fn no_eviction_while_there_is_room() {
    let slots = Slots::new(&Limits {
        connections: 32,
        ..Limits::default()
    });
    // a burst of one client: all pending, none evicted
    let burst: Vec<_> = (0..32).map(|_| slots.take(ip("10.0.0.1")).unwrap()).collect();
    assert!(burst.iter().all(|slot| !slot.evicted()));
    assert_eq!(slots.counts(), (32, 32));
    // every slot pending in one group, all young: its group is over its share of two groups, so its oldest goes
    let other = slots.take(ip("10.0.0.2")).unwrap();
    assert!(burst[0].evicted());
    assert!(!other.evicted());
}

#[test]
fn the_biggest_group_gives_way_and_a_young_connection_of_a_small_one_never() {
    let slots = Slots::new(&Limits {
        connections: 6,
        pending_grace: Duration::from_secs(60),
        ..Limits::default()
    });
    let keyed = slots.take(ip("10.0.0.9")).unwrap();
    let attacker: Vec<_> = (0..5).map(|_| slots.take(ip("10.0.0.1")).unwrap()).collect();
    // full: a newcomer of another group evicts the attacker's oldest (its group over its share of 3)
    let newcomer = slots.take(ip("10.0.0.7")).unwrap();
    assert!(attacker[0].evicted());
    assert!(!keyed.evicted());
    // the attacker churns: its own connections go, never the young ones of the small groups
    let churned: Vec<_> = (0..8).filter_map(|_| slots.take(ip("10.0.0.1"))).collect();
    assert!(!keyed.evicted() && !newcomer.evicted());
    assert!(!churned.is_empty());
    // past their key, connections are never evicted; with every slot past it or young within its share, none goes
    keyed.admit();
    newcomer.admit();
    let open = slots.counts().0;
    assert_eq!(open, 6);
}

#[test]
fn pending_connections_past_their_grace_may_go_whatever_their_group() {
    let slots = Slots::new(&Limits {
        connections: 2,
        pending_grace: Duration::ZERO,
        ..Limits::default()
    });
    let first = slots.take(ip("10.0.0.1")).unwrap();
    let second = slots.take(ip("10.0.0.2")).unwrap();
    second.admit();
    let third = slots.take(ip("10.0.0.3")).unwrap();
    assert!(first.evicted());
    third.admit();
    // every slot past its key: none to give
    assert!(slots.take(ip("10.0.0.4")).is_none());
    drop((first, second, third));
    assert_eq!(slots.counts(), (0, 0));
}

#[test]
fn a_client_with_no_key_behind_a_keyed_ones_address_cannot_lock_others_out() {
    let slots = Slots::new(&Limits {
        connections: 8,
        pending_grace: Duration::from_secs(60),
        ..Limits::default()
    });
    // a keyed client, and one with no key at its address (one NAT), which fills the pool with young connections
    let keyed = slots.take(ip("10.0.0.9")).unwrap();
    keyed.admit();
    let shared: Vec<_> = (0..7).map(|_| slots.take(ip("10.0.0.9")).unwrap()).collect();
    assert!(shared.iter().all(|slot| !slot.evicted()));
    // a newcomer of another group still gets a slot: the shared group is over its cap (half the pool at most)
    let other = slots.take(ip("10.0.0.1")).unwrap();
    assert!(!other.evicted());
    assert_eq!(shared.iter().filter(|slot| slot.evicted()).count(), 1);
    // and the shared group's own newcomers cannot take the other group's young slot while it is over its cap
    let more: Vec<_> = (0..6).filter_map(|_| slots.take(ip("10.0.0.9"))).collect();
    assert!(!other.evicted(), "{} taken", more.len());
    assert!(!keyed.evicted());
}

#[test]
fn a_keyed_clients_burst_stands_against_a_flood_of_groups() {
    let slots = Slots::new(&Limits {
        connections: 64,
        pending_grace: Duration::from_secs(60),
        ..Limits::default()
    });
    let keyed = slots.take(ip("10.0.0.9")).unwrap();
    keyed.admit();
    // eight attacker addresses fill the rest of the pool with idle connections
    let idle: Vec<_> = (0..63)
        .map(|n| slots.take(ip(&format!("10.0.1.{}", n % 8))).unwrap())
        .collect();
    assert_eq!(slots.counts(), (64, 63));
    // the keyed client's burst of 32, none of it yet past its key: all kept, each taking an attacker's slot
    let burst: Vec<_> = (0..32).map(|_| slots.take(ip("10.0.0.9")).unwrap()).collect();
    assert!(burst.iter().all(|slot| !slot.evicted()));
    assert_eq!(idle.iter().filter(|slot| slot.evicted()).count(), 32);
    assert!(!keyed.evicted());
}
