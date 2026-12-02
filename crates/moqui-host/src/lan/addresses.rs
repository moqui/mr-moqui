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

//! The local addresses the LAN path announces: `client-lan@addresses` first (a routed network's, a name on a site's
//! DNS), then the host's own interface addresses, private IPv4 first, when that is set or DNS-SD is on (`super::start`).
//! Loopback and link-local addresses are left out (another machine cannot use them, and an IPv6 link-local one needs its
//! zone), and so are the virtual interfaces of containers and VMs and anything past [`MOST`].

use std::net::IpAddr;

/// The most addresses announced: an app tries each in turn while the public name is out of reach.
const MOST: usize = 8;

/// The host's interface addresses but those of its virtual interfaces ([`virtual_interface`]), or none when they cannot
/// be read (logged).
pub(super) fn interfaces() -> Vec<IpAddr> {
    match if_addrs::get_if_addrs() {
        Ok(found) => found
            .into_iter()
            .filter(|interface| !virtual_interface(&interface.name))
            .map(|interface| interface.ip())
            .collect(),
        Err(err) => {
            tracing::warn!("LAN path: the interface addresses could not be read: {err}");
            Vec::new()
        }
    }
}

/// The addresses to announce, `host:port` (`[v6]:port`): those of `conf` (comma or space separated, host or
/// host:port, `port` when none), then `interfaces` that another machine can reach, each once.
pub(super) fn announced(conf: &str, port: u16, interfaces: &[IpAddr]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |address: String| {
        if out.len() < MOST && !out.contains(&address) {
            out.push(address);
        }
    };
    for entry in conf
        .split([',', ' ', '\n', '\t'])
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
    {
        add(with_port(entry, port));
    }
    let mut reachable: Vec<IpAddr> = interfaces
        .iter()
        .map(|ip| ip.to_canonical())
        .filter(|ip| usable(*ip))
        .collect();
    // private IPv4 first (the LAN most apps are on), then other IPv4, then IPv6
    reachable.sort_by_key(|ip| match ip {
        IpAddr::V4(v4) if v4.is_private() => 0,
        IpAddr::V4(_) => 1,
        IpAddr::V6(_) => 2,
    });
    for ip in reachable {
        add(match ip {
            IpAddr::V4(v4) => format!("{v4}:{port}"),
            IpAddr::V6(v6) => format!("[{v6}]:{port}"),
        });
    }
    out
}

/// An entry of `client-lan@addresses` with its port: as given when it has one, else with `port`.
fn with_port(entry: &str, port: u16) -> String {
    if entry.parse::<std::net::SocketAddr>().is_ok() {
        return entry.to_string();
    }
    if let Ok(ip) = entry.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => format!("{v4}:{port}"),
            IpAddr::V6(v6) => format!("[{v6}]:{port}"),
        };
    }
    // a host name, with or without a port
    match entry.rsplit_once(':') {
        Some((_, given)) if given.parse::<u16>().is_ok() => entry.to_string(),
        _ => format!("{entry}:{port}"),
    }
}

/// Whether `name` is a virtual interface of containers or VMs on this host (Docker's and Podman's bridges, libvirt's,
/// veth pairs, the CNI and overlay networks): its addresses reach nothing another machine on the LAN can.
pub(super) fn virtual_interface(name: &str) -> bool {
    const PREFIXES: [&str; 13] = [
        "docker", "br-", "virbr", "veth", "podman", "cni", "flannel", "cali", "vxlan", "lxc", "lxd", "vmnet", "vboxnet",
    ];
    PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

/// Whether another machine can use `ip`: not loopback, unspecified, multicast or link-local.
fn usable(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => !(v4.is_loopback() || v4.is_unspecified() || v4.is_link_local() || v4.is_multicast()),
        IpAddr::V6(v6) => {
            let link_local = (v6.segments()[0] & 0xffc0) == 0xfe80;
            !(v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() || link_local)
        }
    }
}
