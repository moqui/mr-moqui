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

use std::collections::HashSet;

use moqui_core::edge::replica::ReplicaValue;
use serde_json::json;

use super::{blocked_servers, is_username, Known, KnownJids, NodeJids};

fn set(items: &[&str]) -> HashSet<String> {
    items.iter().map(|item| (*item).to_string()).collect()
}

#[test]
fn a_jid_is_known_by_its_nodes_copies_and_left_to_a_node_whose_set_is_not_whole_yet() {
    let mut known = KnownJids::default();
    known.nodes.insert(
        "local-a".to_string(),
        NodeJids {
            users: set(&["ann", "john.doe"]),
            rooms: set(&["family"]),
            numbers: set(&["+15550100002"]),
        },
    );
    known.loaded = set(&["local-a"]);
    assert_eq!(known.find("local-a", "ann", false), Known::Yes);
    assert_eq!(known.find("local-a", "+15550100002", false), Known::Yes);
    assert_eq!(known.find("local-a", "family", true), Known::Yes);
    // a user's name is no room, a room's no user, and another number is not the node's
    assert_eq!(known.find("local-a", "family", false), Known::No);
    assert_eq!(known.find("local-a", "ann", true), Known::No);
    assert_eq!(known.find("local-a", "+15550100003", false), Known::No);
    // a node whose set has not been sent whole decides itself
    assert_eq!(known.find("local-b", "ann", false), Known::NotLoaded);
}

#[test]
fn a_room_or_number_not_here_is_answered_and_a_username_never_is() {
    assert!(is_username("bob", false));
    assert!(!is_username("+15550100001", false));
    assert!(!is_username("lobby", true));
}

#[test]
fn a_paired_nodes_list_blocks_the_servers_with_a_date() {
    let copy = |domain: &str, blocked_date: serde_json::Value| ReplicaValue {
        paired_node_id: "local-a".to_string(),
        set_name: super::BLOCK_SET.to_string(),
        entity_name: "moqui.xmpp.XmppRemoteDomain".to_string(),
        pk: json!({ "remoteDomain": domain }),
        fields: json!({ "blockedDate": blocked_date }),
    };
    let copies = [
        copy("spam.example", json!(1_766_000_000_000_i64)),
        copy("listed.example", json!(null)),
        copy("bad.example", json!("2026-12-23T00:00:00Z")),
    ];
    assert_eq!(blocked_servers(&copies), ["spam.example", "bad.example"]);
}
