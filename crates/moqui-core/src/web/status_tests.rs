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

use super::{allowed, forwarded_unnamed};
use crate::web::address::ClientAddressing;
use crate::web::RequestVia::{Direct, Edge};

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

/// The connection's own address, with no proxy in between.
fn peer_allowed(configured: &str, peer: &str, via: crate::web::RequestVia) -> bool {
    allowed(configured, ip(peer), ip(peer), via, false)
}

#[test]
fn status_routes_answer_this_machine_and_the_listed_addresses() {
    assert!(peer_allowed("", "127.0.0.1", Direct));
    assert!(peer_allowed("", "::1", Direct));
    // an IPv4 peer seen through a dual-stack socket is its IPv4 address
    assert!(peer_allowed("", "::ffff:127.0.0.1", Direct));
    assert!(!peer_allowed("127.0.0.1", "203.0.113.5", Direct));
    // all of 127.0.0.0/8 is loopback (a client spec's own address on a test server)
    assert!(peer_allowed("", "127.1.0.7", Direct));
    assert!(!peer_allowed("", "128.0.0.1", Direct));
    assert!(peer_allowed("10.0.0.9, 203.0.113.5", "203.0.113.5", Direct));
    // a pattern, as WebUtilities.ipMatches takes them
    assert!(peer_allowed("10.0.0.*", "10.0.0.9", Direct));
    assert!(!peer_allowed("10.0.0.*", "10.0.1.9", Direct));
    // the loopback client an edge node names is not this machine (SEC-CLU-01); a listed address still is allowed
    assert!(!peer_allowed("", "127.0.0.1", Edge));
    assert!(!peer_allowed("", "::1", Edge));
    assert!(peer_allowed("203.0.113.5", "203.0.113.5", Edge));
}

/// A proxy on this machine forwards every client from loopback: the client its header names must be listed in
/// `status-ips`, a loopback one too (SEC-WEB-11).
#[test]
fn status_routes_check_the_client_a_proxy_names() {
    let local = ip("127.0.0.1");
    let through = |configured: &str, client: &str| allowed(configured, local, ip(client), Direct, false);
    // the local proxy forwarding a client from the internet, or one that names loopback
    assert!(!through("", "198.51.100.7"));
    assert!(!through("", "::1"));
    assert!(!through("", "127.0.0.2"));
    // the monitor named in status-ips, through the proxy
    assert!(through("10.0.0.9", "10.0.0.9"));
    assert!(through("10.0.0.9", "::ffff:10.0.0.9"));
    // a listed proxy forwarding a client that is not listed
    let proxy = ip("10.0.0.2");
    assert!(!allowed("10.0.0.2", proxy, ip("198.51.100.7"), Direct, false));
    // passed on by a proxy on this machine with no believed header for its client: not a probe of this machine's
    assert!(!allowed("127.0.0.1", local, local, Direct, true));
    // nor one by a proxy elsewhere, though status-ips lists its address; what that machine asks itself is answered
    assert!(!allowed("10.0.0.2", proxy, proxy, Direct, true));
    assert!(allowed("10.0.0.2", proxy, proxy, Direct, false));
}

/// A forwarding header says a proxy passed the request on; a believed `client-ip-header` says for whom.
#[test]
fn a_forwarded_request_names_its_client_by_the_believed_header_only() {
    let local = ip("127.0.0.1");
    let unset = ClientAddressing::new("", Vec::new());
    let real_ip = ClientAddressing::new("X-Real-IP", Vec::new());
    assert!(!forwarded_unnamed(["host"], local, &unset));
    assert!(forwarded_unnamed(["x-forwarded-for"], local, &unset));
    assert!(forwarded_unnamed(["x-forwarded-for"], local, &real_ip));
    assert!(!forwarded_unnamed(["x-forwarded-for", "x-real-ip"], local, &real_ip));
}
