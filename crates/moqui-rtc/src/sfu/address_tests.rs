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

//! Whose the datagrams from an address are ([`super::addresses`]), on the in-memory network: what somebody in a call can
//! do with checks of their own leg that are said to come from somewhere else, and what a phone that moves needs.

use std::net::SocketAddr;
use std::time::Duration;

use str0m::media::MediaKind;

use super::addresses::{Address, CHECKED_MOST, HELD_FOR, HELD_MOST};
use super::testnet::{Net, ROOM};
use super::{LegKey, Proto, SfuConfig, SfuEvent};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// A call of A and M, connected.
fn call() -> Net {
    let mut net = Net::new();
    net.join("A", false);
    net.join("M", false);
    net.run(secs(1));
    assert!(net.client("A").connected && net.client("M").connected);
    net
}

/// What the SFU says is the leg's; nothing of a leg that is gone.
fn held(net: &Net, leg: &str) -> Vec<Address> {
    assert!(net.sfu.addresses.agree());
    let id = net.sfu.by_leg.get(&LegKey::new(ROOM, leg));
    id.map(|id| net.sfu.addresses.held(*id)).unwrap_or_default()
}

fn has(net: &Net, leg: &str, address: SocketAddr) -> bool {
    held(net, leg).contains(&(Proto::Udp, address))
}

/// The audio frames that reach A from `leg` while `run` goes on.
fn heard_by_a(net: &mut Net, leg: &str, run: impl FnOnce(&mut Net)) -> usize {
    let before = net.received("A", leg, MediaKind::Audio);
    run(net);
    net.received("A", leg, MediaKind::Audio) - before
}

/// Of all the addresses a leg was checked from a few are kept, the one its sound comes from among them. A leg that goes on
/// with that ends; an ICE restart, with which its ICE session lets go of them, gives it as many again.
#[test]
fn a_leg_has_few_addresses_and_ends_when_it_is_checked_from_too_many() {
    let mut net = call();
    let mut port = 0;
    let mut forge = |net: &mut Net, count: usize| {
        let check = net.check_of("M", false);
        for _ in 0..count {
            port += 1;
            net.forge(([10, 9, 9, 9], port).into(), &check);
            net.run(ms(4));
        }
    };
    let most = CHECKED_MOST - 10;
    let heard = heard_by_a(&mut net, "M", |net| forge(net, most));
    assert!(heard + 2 >= most * 4 / 20, "all of M's sound: {heard}");
    assert_eq!(held(&net, "M").len(), HELD_MOST);
    assert!(has(&net, "M", net.client("M").public));

    net.move_to("M");
    net.run(secs(1));
    let heard = heard_by_a(&mut net, "M", |net| forge(net, most));
    assert!(heard + 2 >= most * 4 / 20, "and after a restart: {heard}");

    forge(&mut net, 20);
    assert_eq!(net.sfu.generation(&LegKey::new(ROOM, "M")), None);
    let is_told = |e: &SfuEvent| matches!(e, SfuEvent::Disconnected { key, .. } if &*key.leg == "M");
    assert!(net.events.iter().any(is_told), "its page is told, and joins again");
    assert_eq!(net.sfu.addresses.held(2), [], "nothing of it is kept");
    assert_eq!(held(&net, "A").len(), 1);
}

/// B connects as a browser does, whose first checks do not nominate, while M sends checks of their own from B's address.
/// Nothing that comes from there goes to M, nor M's own media to B.
#[test]
fn a_forged_check_takes_nothing_from_a_leg_that_connects() {
    let mut net = call();
    net.join("B", false);
    net.client_mut("B").up.cut = true;
    let from = net.client("B").public;
    let check = net.check_of("B", false);
    assert!(net.forge(from, &check));
    net.client_mut("B").up.cut = false;
    let start = net.now;
    let seen = net.received("M", "A", MediaKind::Audio);
    for _ in 0..30 {
        let check = net.check_of("M", true);
        assert!(net.forge(from, &check), "it is a leg's");
        net.run(ms(100));
        assert!(has(&net, "B", from) && !has(&net, "M", from));
    }
    let connected = net.client("B").connected_at.map(|at| at - start);
    assert!(connected.is_some_and(|after| after < ms(500)), "{connected:?}");
    assert!(net.received("A", "B", MediaKind::Audio) > 100);
    let seen = net.received("M", "A", MediaKind::Audio) - seen;
    assert!(seen > 140, "M is sent their media where they are: {seen}");
}

/// A phone whose address changes more often than addresses are kept goes on in its call each time. The address it left is
/// its own while a check from there may only be late, and then whose check comes from it.
#[test]
fn a_leg_that_moves_keeps_its_call_and_frees_what_it_left() {
    let mut net = call();
    net.join("B", false);
    net.run(secs(1));
    for _ in 0..HELD_MOST + 2 {
        let address = net.rebind("B");
        net.run(secs(3));
        assert!(has(&net, "B", address));
        let heard = heard_by_a(&mut net, "B", |net| net.run(ms(500)));
        assert!(heard > 20, "B is heard from {address}: {heard}");
    }
    let left = net.client("B").public;
    net.rebind("B");
    net.run(HELD_FOR - secs(5));
    let check = net.check_of("M", false);
    net.forge(left, &check);
    assert!(has(&net, "B", left) && !has(&net, "M", left));
    net.run(secs(6));
    net.forge(left, &check);
    assert!(has(&net, "M", left) && !has(&net, "B", left));

    let now = net.now;
    net.sfu.leave(now, &LegKey::new(ROOM, "B"), 1).expect("it left");
    assert!(net.sfu.addresses.agree());
    assert_eq!(net.sfu.addresses.held(3), []);
}

/// Where another media node is can be known before it links a room to this one: a leg that has its address by a forged
/// check, again and again, does not keep the link from connecting, as a link's datagrams do not go by their address.
#[test]
fn a_leg_with_a_node_s_address_leaves_its_link_alone() {
    let mut net = Net::with_leg_node(SfuConfig::default());
    net.join("A", false);
    net.join("M", false);
    net.run(secs(1));
    let node = net.leg_node().addr;
    let forge = |net: &mut Net| {
        let check = net.check_of("M", true);
        net.forge(node, &check);
    };
    forge(&mut net);
    assert!(has(&net, "M", node));
    net.join_leg_node("L", false);
    for _ in 0..20 {
        net.run(ms(100));
        forge(&mut net);
    }
    assert!(has(&net, "M", node));
    assert!(net.events.iter().any(|e| matches!(e, SfuEvent::RelayUp { .. })));
    assert!(net.received("A", "L", MediaKind::Audio) > 50);
    assert!(net.received("L", "A", MediaKind::Audio) > 50);
}
