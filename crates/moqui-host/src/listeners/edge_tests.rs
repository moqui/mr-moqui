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
use std::net::SocketAddr;

use super::{tunnels_overlap, tunnels_wanted, TunnelBinds, NONE_SET};
use crate::listeners::Wanted;

fn wanted(given: &[(&str, &str)], own: Option<SocketAddr>) -> Wanted<TunnelBinds, Vec<String>> {
    let conf: HashMap<String, String> = given
        .iter()
        .map(|(selector, value)| ((*selector).to_string(), (*value).to_string()))
        .collect();
    let setting = |selector: &str| conf.get(selector).cloned().unwrap_or_default();
    let own_port = |address: SocketAddr| (Some(address) == own).then_some("xmpp-server@port");
    tunnels_wanted(&setting, &own_port)
}

fn at(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

/// Each port is its own switch (empty is off), on its host or every address; with none set the entry is off, and a
/// port or host that is not one leaves that port off, named in the notes the row shows, while the others open.
#[test]
fn each_conf_tunnel_port_is_wanted_while_it_is_set() {
    assert_eq!(wanted(&[], None), Wanted::Off(NONE_SET.to_string()));
    assert_eq!(
        wanted(
            &[
                ("edge@ssh-tunnel-port", "2223"),
                ("edge@ssh-tunnel-host", "127.0.0.1"),
                ("edge@xmpp-tls-port", "5223")
            ],
            None
        ),
        Wanted::On {
            bind: vec![("ssh", at("127.0.0.1:2223")), ("xmpps", at("0.0.0.0:5223"))],
            in_place: Vec::new(),
        }
    );
    let Wanted::On { bind, in_place } = wanted(&[("edge@ssh-tunnel-port", "22x"), ("edge@xmpp-port", "5222")], None)
    else {
        panic!("the port that is one opens");
    };
    assert_eq!(bind, vec![("xmpp", at("0.0.0.0:5222"))]);
    assert_eq!(in_place.len(), 1);
    assert!(
        in_place[0].contains("edge@ssh-tunnel-port 22x is not a port"),
        "{in_place:?}"
    );
    // a host that is not an IP address leaves both XMPP ports off
    let Wanted::Off(reason) = wanted(
        &[
            ("edge@xmpp-port", "5222"),
            ("edge@xmpp-tls-port", "5223"),
            ("edge@xmpp-host", "here"),
        ],
        None,
    ) else {
        panic!("no port is left");
    };
    assert!(reason.contains("edge@xmpp-host here is not an IP address"), "{reason}");
}

/// On an all-in-one node a tunnel port that is the server's own XMPP port is not listened on, and the row says why.
#[test]
fn a_port_that_is_the_servers_own_xmpp_port_is_left_off() {
    let own = at("0.0.0.0:5222");
    let Wanted::On { bind, in_place } = wanted(
        &[("edge@xmpp-port", "5222"), ("edge@ssh-tunnel-port", "2223")],
        Some(own),
    ) else {
        panic!("the SSH port opens");
    };
    assert_eq!(bind, vec![("ssh", at("0.0.0.0:2223"))]);
    assert!(
        in_place[0].contains("server's own XMPP port (xmpp-server@port)"),
        "{in_place:?}"
    );
}

/// A start takes over a port on the same address, so only a port it opens anew can collide with the old ones: the
/// same port on an address that overlaps, any kind; a port of the kernel's choosing never collides.
#[test]
fn only_a_new_port_on_a_held_one_stops_the_old_ports_first() {
    let old: TunnelBinds = vec![("ssh", at("0.0.0.0:2223")), ("xmpp", at("0.0.0.0:5222"))];
    // one more port, one fewer, one moved elsewhere: the others are taken over
    assert!(!tunnels_overlap(&old, &vec![("ssh", at("0.0.0.0:2223"))]));
    let more = vec![
        ("ssh", at("0.0.0.0:2223")),
        ("xmpp", at("0.0.0.0:5222")),
        ("xmpps", at("0.0.0.0:5223")),
    ];
    assert!(!tunnels_overlap(&old, &more));
    assert!(!tunnels_overlap(
        &old,
        &vec![("ssh", at("0.0.0.0:2224")), ("xmpp", at("0.0.0.0:5222"))]
    ));
    // the same port on a narrower address, or another kind on a held port
    assert!(tunnels_overlap(&old, &vec![("ssh", at("127.0.0.1:2223"))]));
    assert!(tunnels_overlap(&old, &vec![("xmpps", at("0.0.0.0:5222"))]));
    let any: TunnelBinds = vec![("ssh", at("127.0.0.1:0"))];
    assert!(!tunnels_overlap(&any, &vec![("xmpp", at("127.0.0.1:0"))]));
}

/// A port that collides with one before it in the set (the XMPP ports on one port, or one on SSH's) is left closed and
/// named, as the start could not open both; the others open.
#[test]
fn a_port_another_of_the_set_takes_is_left_closed() {
    let Wanted::On { bind, in_place } = wanted(
        &[
            ("edge@ssh-tunnel-port", "5222"),
            ("edge@xmpp-port", "5222"),
            ("edge@xmpp-tls-port", "5223"),
        ],
        None,
    ) else {
        panic!("the SSH port and the direct TLS port open");
    };
    assert_eq!(bind, vec![("ssh", at("0.0.0.0:5222")), ("xmpps", at("0.0.0.0:5223"))]);
    assert_eq!(in_place.len(), 1);
    assert!(
        in_place[0].contains("edge@xmpp-port 0.0.0.0:5222 is edge@ssh-tunnel-port's port too"),
        "{in_place:?}"
    );
    // a port of the kernel's choosing collides with none
    let Wanted::On { bind, .. } = wanted(&[("edge@xmpp-port", "0"), ("edge@xmpp-tls-port", "0")], None) else {
        panic!("both open");
    };
    assert_eq!(bind.len(), 2);
}
