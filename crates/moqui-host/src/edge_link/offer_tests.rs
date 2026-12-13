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

use moqui_core::cluster::MemberReport;

use super::{ip_list, mx_host, sender_addresses};

/// The MX host is `edge@mx-host` when set (behind a front node, the front's name), else `smtp-server@hostname`, else
/// the first public name (E19).
#[test]
fn the_mx_host_is_edge_mx_host_then_the_smtp_hostname_then_the_public_name() {
    let names = vec!["edge.example.net".to_string(), "other.example.net".to_string()];
    assert_eq!(
        mx_host(" front.example.com ", "mail.example.net", &names),
        "front.example.com"
    );
    assert_eq!(mx_host("", "mail.example.net", &names), "mail.example.net");
    assert_eq!(mx_host("", " ", &names), "edge.example.net");
    assert_eq!(mx_host("", "", &[]), "");
}

/// The mail's sender addresses are this node's own and each live member's of its cluster, each once; a member that is
/// not live, and an item that is not an address, are left out; with no cluster they are this node's own.
#[test]
fn the_sender_addresses_are_each_live_members_from_the_cluster_rows() {
    let row = |id: &str, live: bool, addresses: &str| MemberReport {
        instance_id: id.to_string(),
        live,
        mail_addresses: addresses.to_string(),
        ..MemberReport::default()
    };
    let own = ip_list("198.51.100.11, 2001:db8::11", |_| {});
    let rows = [
        row("edge-1", true, "198.51.100.11,2001:db8::11"),
        row("edge-2", true, "198.51.100.12 2001:DB8::12 not-an-address"),
        row("edge-3", false, "198.51.100.13"),
        row("edge-4", true, ""),
    ];
    assert_eq!(
        sender_addresses(&own, &rows),
        ["198.51.100.11", "2001:db8::11", "198.51.100.12", "2001:db8::12"]
    );
    assert_eq!(
        sender_addresses(&own, &[]),
        ["198.51.100.11", "2001:db8::11"],
        "no cluster"
    );
    let mut bad = Vec::new();
    assert!(ip_list("edge.example.net", |text| bad.push(text.to_string())).is_empty());
    assert_eq!(bad, ["edge.example.net"]);
}
