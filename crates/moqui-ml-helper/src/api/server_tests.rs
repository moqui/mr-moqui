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
use std::sync::atomic::Ordering;

use super::Slots;
use crate::api::Limits;

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn pending_connections_are_evicted_oldest_first_and_admitted_ones_never() {
    let limits = Limits {
        connections: 3,
        pending: 2,
        pending_per_peer: 1,
        ..Limits::default()
    };
    let slots = Slots::new(&limits);
    let first = slots.take(ip("10.0.0.1")).unwrap();
    // the same address again: its own oldest goes
    let second = slots.take(ip("10.0.0.1")).unwrap();
    assert!(first.evict.evicted.load(Ordering::SeqCst));
    assert_eq!(slots.counts(), (1, 1));
    second.admit();
    let third = slots.take(ip("10.0.0.2")).unwrap();
    let fourth = slots.take(ip("10.0.0.3")).unwrap();
    assert_eq!(slots.counts(), (3, 2));
    // full: the oldest pending goes, never the admitted one
    let fifth = slots.take(ip("10.0.0.4")).unwrap();
    assert!(third.evict.evicted.load(Ordering::SeqCst));
    assert!(!second.evict.evicted.load(Ordering::SeqCst));
    fourth.admit();
    fifth.admit();
    // every slot past its key: none to give
    assert!(slots.take(ip("10.0.0.5")).is_none());
    // the evicted ones' slots passed on already; the others' come back when dropped
    drop((first, third));
    assert_eq!(slots.counts(), (3, 0));
    drop((second, fourth, fifth));
    assert_eq!(slots.counts(), (0, 0));
}
