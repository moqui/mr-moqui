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
use std::time::Instant;

use super::{parent, Blocks, Limits, Source};

fn address(last: u8) -> IpAddr {
    IpAddr::from([192, 0, 2, last])
}

/// A domain has its rate, two domains of one server together more than one, and each allowance fills again with time.
#[test]
fn a_domain_has_its_burst_and_gets_its_rate_back() {
    let limits = Limits::new(1.0, 3.0);
    let now = Instant::now();
    let taken = |domain: &str, source: u8, now: Instant| {
        (0..100)
            .take_while(|_| limits.allow(domain, address(source), now))
            .count()
    };
    assert_eq!(taken("a.example.org", 1, now), 3);
    assert_eq!(taken("rooms.a.example.org", 1, now), 3, "another domain has its own");
    assert_eq!(taken("b.example.net", 2, now), 3, "another server has its own");
    assert_eq!(taken("a.example.org", 1, now + std::time::Duration::from_secs(2)), 2);
}

/// A stanza past the rate is told how long until the next one may go, and takes nothing until then.
#[test]
fn a_stanza_past_the_rate_is_told_its_wait() {
    let limits = Limits::new(2.0, 1.0);
    let now = Instant::now();
    let half = std::time::Duration::from_millis(500);
    assert_eq!(limits.wait("a.example.org", address(1), now), None);
    assert_eq!(limits.wait("a.example.org", address(1), now), Some(half));
    assert_eq!(limits.wait("a.example.org", address(1), now + half), None);
}

/// The domains of one parent share a limit, those at one source address too, and a server elsewhere keeps its own.
#[test]
fn domains_of_one_parent_and_of_one_source_share_a_limit() {
    let limits = Limits::new(1.0, 1.0);
    let now = Instant::now();
    let allowed = |domains: &[String], source: &dyn Fn(usize) -> u8| {
        domains
            .iter()
            .enumerate()
            .filter(|(index, domain)| limits.allow(domain, address(source(*index)), now))
            .count()
    };
    let one_parent: Vec<String> = (0..6).map(|n| format!("s{n}.example.org")).collect();
    assert_eq!(allowed(&one_parent, &|index| index as u8), 4);
    let one_source: Vec<String> = (0..6).map(|n| format!("host{n}.net")).collect();
    assert_eq!(allowed(&one_source, &|_| 100), 4);
    assert!(limits.allow("elsewhere.example", address(200), now));
    // the servers behind a trusted load balancer are not one source
    let behind: Vec<String> = (0..6).map(|n| format!("behind{n}.net")).collect();
    let taken = behind.iter().filter(|domain| limits.allow(domain, Source::Many, now));
    assert_eq!(taken.count(), 6);
}

/// The domains of one server have as many streams through a load balancer as one source has, and a place is free again
/// when its stream ends.
#[test]
fn the_streams_of_one_server_through_a_balancer_are_counted() {
    let limits = Limits::new(1.0, 1.0);
    let mut places: Vec<_> = (0..super::BALANCED)
        .map(|n| limits.place(&format!("s{n}.example.org")).expect("a place"))
        .collect();
    assert!(places[0].is_of("rooms.example.org") && !places[0].is_of("example.net"));
    assert!(limits.place("example.org").is_none());
    assert!(limits.place("example.net").is_some(), "another server has its own");
    places.pop();
    let again = limits.place("example.org");
    assert!(again.is_some() && limits.place("example.org").is_none());
    drop((places, again));
    assert!(super::lock(&limits.balanced).is_empty());
}

#[test]
fn a_parent_is_the_domain_a_party_holds() {
    assert_eq!(parent("example.org"), "example.org");
    assert_eq!(parent("a.b.example.org"), "example.org");
    assert_eq!(parent("a.example.co.uk"), "example.co.uk");
    assert_eq!(parent("example.co.uk"), "example.co.uk");
    assert_eq!(parent("localhost"), "localhost");
}

#[test]
fn a_domains_own_list_holds_for_it_alone_and_the_nodes_for_every_domain() {
    let blocks = Blocks::default();
    let each = |ours: &str| [(ours.to_string(), vec!["Spam.Example.".to_string()])];
    assert!(blocks.set_each(each("a.example")));
    assert!(!blocks.set_each(each("A.example")), "the same lists");
    assert!(
        blocks.is_blocked_for("a.example", "rooms.spam.example"),
        "its subdomains too"
    );
    assert!(!blocks.is_blocked_for("b.example", "spam.example"));
    assert!(!blocks.is_blocked("spam.example"));
    assert!(blocks.list().is_empty());
    assert!(blocks.set(["bad.example".to_string()]));
    assert!(blocks.is_blocked("bad.example"));
    assert!(blocks.is_blocked_for("a.example", "bad.example") && blocks.is_blocked_for("b.example", "bad.example"));
    assert!(blocks.set_each([]), "lifted");
    assert!(!blocks.is_blocked_for("a.example", "spam.example"));
    assert_eq!(blocks.list(), ["bad.example"], "the node's own stays");
}
