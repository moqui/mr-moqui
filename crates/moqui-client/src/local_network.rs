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

//! The local network, which Android 17 lets an app reach only with the person's leave (`ACCESS_LOCAL_NETWORK`, for an app
//! built for it): without it a connection to a local address runs into its timeout and DNS-SD finds nothing. The host sets
//! how the person is asked ([`set_ask`]; the phone's `LocalNetwork.kt`), and the crate says when the local network is first
//! needed: a sign-in to a server on it or a radio on it, a request to an account's server on it, and the search for a server
//! whose public name is out of reach ([`crate::lan`]). On the desktop nothing is set, and nothing is asked.

use std::collections::HashSet;
use std::net::{IpAddr, ToSocketAddrs as _};
use std::sync::{Mutex, OnceLock};

use moqui_lib::error::Error;
use moqui_lib::sync::lock;

/// What a person who did not allow it is told, where they asked for something on the local network.
pub const NOT_ALLOWED: &str =
    "That address is on your local network, which this app may not use: allow Nearby devices for \
    this app in Android's settings, then try again";

/// What the local network is needed for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// The person signs in to a server on it, or adds a radio on it: asked each time, and the answer waited for.
    Person,
    /// An account's server is on it: asked once while the app runs, with the app in front, and the answer waited for.
    Server,
    /// A server out of reach by its name is looked for on it: asked once, with the app in front, and not waited for, so
    /// the requests do not wait; a later search has the answer.
    Search,
}

/// Asks the person when they have not allowed it yet; whether the app may use the local network now.
pub type Ask = Box<dyn Fn(Need) -> bool + Send + Sync>;

/// Who asks, and the servers known to be on the local network by the address their name gave.
struct LocalNetwork {
    ask: Ask,
    servers: Mutex<HashSet<String>>,
}

static HOST: OnceLock<LocalNetwork> = OnceLock::new();

/// Set how the person is asked, once for the process; false when it was set already.
pub fn set_ask(ask: Ask) -> bool {
    HOST.set(LocalNetwork::new(ask)).is_ok()
}

/// The person has the app connect to `server` (a base URL, or a host) now.
///
/// # Errors
///
/// Returns [`NOT_ALLOWED`] for a server on the local network the app may not use.
pub(crate) fn person_connects(server: &str) -> Result<(), Error> {
    HOST.get().map_or(Ok(()), |host| host.person_connects(server))
}

/// A request goes to an account's `server`.
pub(crate) fn request_to(server: &str) {
    if let Some(host) = HOST.get() {
        host.request_to(server);
    }
}

/// An account's `server` was not reached by its name.
pub(crate) fn not_reached(server: &str) {
    if let Some(host) = HOST.get() {
        host.not_reached(server);
    }
}

/// Whether a server may be looked for on the local network.
pub(crate) fn may_search() -> bool {
    HOST.get().is_none_or(|host| (host.ask)(Need::Search))
}

impl LocalNetwork {
    fn new(ask: Ask) -> Self {
        Self {
            ask,
            servers: Mutex::default(),
        }
    }

    fn person_connects(&self, server: &str) -> Result<(), Error> {
        let host = host_of(server);
        if (local_name(&host) || resolves_local(&host)) && !(self.ask)(Need::Person) {
            return Err(Error::new(NOT_ALLOWED));
        }
        Ok(())
    }

    fn request_to(&self, server: &str) {
        let host = host_of(server);
        if local_name(&host) || lock(&self.servers).contains(&host) {
            (self.ask)(Need::Server);
        }
    }

    /// A public name may give a local address (a company's own DNS): looked up only once the server was not reached, so a
    /// request to a server on the internet costs no lookup of its own.
    fn not_reached(&self, server: &str) {
        let host = host_of(server);
        if !local_name(&host) && resolves_local(&host) {
            lock(&self.servers).insert(host);
        }
    }
}

/// The host of a base URL, or of a bare host, in lower case and without an IPv6 address's brackets.
fn host_of(server: &str) -> String {
    let host = reqwest::Url::parse(server)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_else(|| server.trim().to_string());
    host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase()
}

/// Whether a host is on the local network by what it says: a local address, or a name only a local network gives (with no
/// dot, or as `.local`). The device itself is not on it.
fn local_name(host: &str) -> bool {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return local_ip(&ip);
    }
    host != "localhost"
        && !host.is_empty()
        && (!host.contains('.')
            || [".local", ".lan", ".home.arpa", ".internal"]
                .iter()
                .any(|suffix| host.ends_with(suffix)))
}

/// Whether a name gives a local address.
fn resolves_local(host: &str) -> bool {
    (host, 443)
        .to_socket_addrs()
        .is_ok_and(|mut addresses| addresses.any(|address| local_ip(&address.ip())))
}

/// A private, shared (100.64.0.0/10), link-local or unique-local address; not a loopback one, which Android does not count.
fn local_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            v4.is_private() || v4.is_link_local() || (octets[0] == 100 && octets[1] & 0xc0 == 64)
        }
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or_else(
            || (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
            |v4| local_ip(&IpAddr::V4(v4)),
        ),
    }
}

#[cfg(test)]
#[path = "local_network_tests.rs"]
mod tests;
