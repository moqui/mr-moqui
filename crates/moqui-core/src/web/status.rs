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

//! Whom the status routes answer: the host's `/health` and `/metrics`, and the webroot's `/status` transition
//! (`ec.web.mayReadStatus`). One rule for the three, so what one tells nobody the others do not either.

use std::net::IpAddr;

use super::address::{is_forwarding, ClientAddressing};
use super::{client_addressing, client_ip, ip_matches, RequestVia, WebRequest};
use crate::context::ExecutionContextFactory;

/// Whether the status routes answer a request. Its connection's `peer` is this machine (any in 127.0.0.0/8, which a
/// client spec's own address on a test server is, or `::1`, not named by an edge node), or matches `configured` (the
/// webapp's `status-ips`, patterns as [`ip_matches`] takes them); and when a believed `client-ip-header` names another
/// `client`, that client matches `configured` too. A reverse proxy on this machine forwards every client from loopback,
/// and an address a header names is never this machine's own (SEC-WEB-11). So one from loopback that a proxy passed on
/// with no believed header to say for whom (`unnamed`, [`forwarded_unnamed`]) is not this machine's either; an edge node
/// names its client itself.
pub fn allowed(configured: &str, peer: IpAddr, client: IpAddr, via: RequestVia, unnamed: bool) -> bool {
    let (peer, client) = (peer.to_canonical(), client.to_canonical());
    let listed = |address: IpAddr| ip_matches(configured, &address.to_string());
    let local = peer.is_loopback() && via != RequestVia::Edge;
    (local || listed(peer))
        && (client == peer || listed(client))
        && !(unnamed && peer.is_loopback() && via == RequestVia::Direct)
}

/// Whether a proxy passed on a request with the headers `names` (lowercase; [`is_forwarding`] says which are a proxy's)
/// and no believed `client-ip-header` among them names its client.
pub fn forwarded_unnamed<'a>(
    names: impl IntoIterator<Item = &'a str>,
    peer: IpAddr,
    addressing: &ClientAddressing,
) -> bool {
    let (mut passed_on, mut named) = (false, false);
    for name in names {
        passed_on |= is_forwarding(name, addressing.header());
        named |= name == addressing.header();
    }
    passed_on && !(named && addressing.believes(peer.to_canonical()))
}

/// [`allowed`] for `request`, by the webroot's `status-ips`; false for one with no peer address.
pub fn request_allowed(factory: &ExecutionContextFactory, request: &WebRequest) -> bool {
    let Ok(peer) = request.peer_ip.trim().parse::<IpAddr>() else {
        return false;
    };
    let client = client_ip(request).trim().parse::<IpAddr>().unwrap_or(peer);
    let names = request.headers.keys().map(String::as_str);
    let unnamed = forwarded_unnamed(names, peer, &client_addressing());
    allowed(
        &factory.webapp_setting("webroot", "status-ips"),
        peer,
        client,
        request.via,
        unnamed,
    )
}

#[cfg(test)]
#[path = "status_tests.rs"]
mod tests;
