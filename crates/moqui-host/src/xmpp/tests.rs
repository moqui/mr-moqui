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

//! The XMPP connection admission: the per-source cap counts an IPv6 /64 as one source, and the failed sign-ins outlive a
//! node; and the client ports the port check takes.

use std::net::IpAddr;

use super::{admit, XmppSlot, PER_SOURCE};

/// The 21st connection from one /64 is refused, from any address in it; another /64 and an IPv4 address are let in,
/// and a closed connection gives its place back (HL-032).
#[test]
fn the_per_source_cap_counts_a_64_as_one_source() {
    let slot = XmppSlot::default();
    let held: Vec<_> = (1..=PER_SOURCE)
        .map(|n| {
            let ip: IpAddr = format!("2001:db8:5:6::{n:x}").parse().unwrap();
            admit(&slot.sources, ip).expect("within the share")
        })
        .collect();
    let next: IpAddr = "2001:db8:5:6:ffff:ffff:ffff:fffe".parse().unwrap();
    assert!(admit(&slot.sources, next).is_none(), "the 21st from the /64");
    let other: IpAddr = "2001:db8:5:7::1".parse().unwrap();
    assert!(admit(&slot.sources, other).is_some());
    let v4: IpAddr = "198.51.100.4".parse().unwrap();
    assert!(admit(&slot.sources, v4).is_some());
    drop(held);
    assert!(admit(&slot.sources, next).is_some());
}

/// The port check takes XMPP's client ports by the merged conf: none while the switch is off, no domain is set or the
/// conf's role is a dedicated edge node, and an empty port leaves that client port off (plans/archive/Runtime-Config.md §3.2).
#[test]
fn the_client_ports_are_checked_only_while_xmpp_is_on_for_a_domain() {
    let conf =
        |xmpp: &str| moqui_lib::node::MNode::parse_text("conf", &format!("<moqui-conf>{xmpp}</moqui-conf>")).unwrap();
    let ports = |xmpp: &str| -> Vec<u16> {
        super::listen_targets(&conf(xmpp))
            .iter()
            .map(|target| target.port)
            .collect()
    };
    assert_eq!(
        ports(r#"<xmpp-server enabled="true" domain="chat.example" port="5222" tls-port="" host="127.0.0.1"/>"#),
        [5222]
    );
    assert_eq!(
        ports(r#"<xmpp-server enabled="true" domain="chat.example" port="5222" tls-port="5223" host="127.0.0.1"/>"#),
        [5222, 5223]
    );
    assert!(ports(r#"<xmpp-server enabled="false" domain="chat.example" port="5222" host="127.0.0.1"/>"#).is_empty());
    assert!(ports(r#"<xmpp-server enabled="true" domain="" port="5222" host="127.0.0.1"/>"#).is_empty());
    // a dedicated edge node by the same conf: its client ports tunnel to its local node
    assert!(ports(
        r#"<instance node-role="edge"/><xmpp-server enabled="true" domain="chat.example" port="5222" host="127.0.0.1"/>"#
    )
    .is_empty());
}

/// ASVS 13.4.6: a node answers no software version, which any user of a federated server may ask for (the refusal is
/// moqui-xmpp's: `with_no_version_to_give_the_version_query_is_refused`).
#[test]
fn a_node_has_no_software_version_to_answer() {
    let setting = |name: &str| {
        let text = match name.rsplit('@').next() {
            Some("domain") => "chat.example",
            Some("port") => "5222",
            Some("enabled") => "true",
            _ => "",
        };
        text.to_string()
    };
    let (bind, live) = super::settings(&setting, "", "").unwrap();
    let config = super::config_of(&bind, &live);
    assert_eq!(
        (config.domain.as_str(), config.software_version.as_str()),
        ("chat.example", "")
    );
}

/// The failed sign-ins are the factory's, not one node's: a source a node blocked is blocked by the next node too, so
/// a new start for another domain, port or host (or a bind kept after a new one failed) unblocks no brute-force source
/// (plans/archive/Runtime-Config.md RC8).
#[test]
fn a_source_blocked_by_one_node_stays_blocked_by_the_next() {
    let context = moqui_core::context::ExecutionContextFactory::test_context();
    let factory = context.factory();
    let first = super::new_server(factory, moqui_xmpp::Config::for_domain("chat.example"), None);
    let source: IpAddr = "198.51.100.9".parse().unwrap();
    let blocked = (0..100).any(|_| moqui_xmpp::conn::note_failure(&first, source));
    assert!(blocked && moqui_xmpp::conn::blocked(&first, source));
    let next = super::new_server(factory, moqui_xmpp::Config::for_domain("other.example"), None);
    assert!(
        moqui_xmpp::conn::blocked(&next, source),
        "still blocked after a new start"
    );
    let other: IpAddr = "198.51.100.10".parse().unwrap();
    assert!(!moqui_xmpp::conn::blocked(&next, other));
}
