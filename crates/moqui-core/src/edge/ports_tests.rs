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

use super::*;
use crate::context::ExecutionContext;

fn open() -> (ExecutionContext, EntityFacade) {
    let ctx = ExecutionContextFactory::test_context();
    let facade = crate::testing::open();
    ctx.factory().set_entity(facade.clone());
    (ctx, facade)
}

fn paired(facade: &EntityFacade, node: &str, status: &str) {
    let mut row = facade.make_value(CLIENT).unwrap();
    for (field, value) in [("pairedNodeId", node), ("keyFingerprint", "ab"), ("statusId", status)] {
        row.set(field, Value::string(value));
    }
    row.create(facade).unwrap();
}

#[test]
fn a_port_row_goes_to_one_active_pairing_and_the_link_is_told() {
    let (ctx, facade) = open();
    let factory = ctx.factory();
    paired(&facade, "local-a", "EdgeClientActive");
    paired(&facade, "local-b", "EdgeClientActive");
    paired(&facade, "local-gone", "EdgeClientRevoked");
    let before = generation(factory);
    let added = add(factory, &facade, "47022", "local-a", "SSH").unwrap();
    assert_eq!(
        added,
        EdgePort {
            port: 47022,
            paired_node_id: "local-a".to_string(),
            tunnel_kind: "ssh".to_string()
        }
    );
    assert!(generation(factory) > before, "the edge link is told");
    add(factory, &facade, "47023", "local-b", "xmpps").unwrap();
    assert_eq!(
        add(factory, &facade, "47022", "local-a", "ssh").unwrap(),
        added,
        "the same row again"
    );
    let refused = |port: &str, node: &str, kind: &str| add(factory, &facade, port, node, kind).unwrap_err().to_string();
    assert!(
        refused("47022", "local-b", "ssh").contains("remove it first"),
        "a port another pairing has"
    );
    assert!(
        refused("47024", "local-gone", "ssh").contains("not an active"),
        "a revoked pairing"
    );
    assert!(refused("47024", "local-a", "telnet").contains("tunnelKind"));
    assert!(refused("0", "local-a", "ssh").contains("not a port"));
    assert!(refused("70000", "local-a", "ssh").contains("not a port"));
    assert_eq!(list(&facade, Some("local-b")).unwrap().len(), 1);
    assert_eq!(
        list(&facade, None)
            .unwrap()
            .iter()
            .map(|port| port.port)
            .collect::<Vec<_>>(),
        vec![47022, 47023]
    );
    let at = generation(factory);
    assert!(remove(factory, &facade, "47022").unwrap());
    assert!(!remove(factory, &facade, "47022").unwrap());
    assert!(generation(factory) > at);
    assert_eq!(list(&facade, None).unwrap().len(), 1);
}

#[test]
fn a_port_of_this_nodes_own_listeners_is_no_rows() {
    let properties = |name: &str| match name {
        "edge@ssh-tunnel-port" => "2222".to_string(),
        "webapp-list/webapp[webroot]@https-listen-port" => " 8443 ".to_string(),
        "webapp-list/webapp[webroot]@http-listen-port" => "8080".to_string(),
        "ssh-server@port" => "2200".to_string(),
        _ => String::new(),
    };
    let reserved = |port: u16| reserved_in(port, false, properties);
    assert_eq!(reserved(2222).as_deref(), Some("edge@ssh-tunnel-port"));
    assert_eq!(
        reserved(443).as_deref(),
        Some("webapp-list/webapp[webroot]@https-port"),
        "set or not, the usual port"
    );
    // the web listeners' ports written in the conf (plans/archive/Runtime-Config.md §3.2), and gRPC's usual one while unset
    assert_eq!(
        reserved(8443).as_deref(),
        Some("webapp-list/webapp[webroot]@https-listen-port")
    );
    assert_eq!(
        reserved(8080).as_deref(),
        Some("webapp-list/webapp[webroot]@http-listen-port")
    );
    assert_eq!(
        reserved(4317).as_deref(),
        Some("webapp-list/webapp[webroot]@grpc-listen-port")
    );
    // a usual port set elsewhere is free: SSH on 2200 leaves 22 to a paired Git host's row
    assert_eq!(reserved(2200).as_deref(), Some("ssh-server@port"));
    assert_eq!(reserved(22), None);
    // as the default conf writes them now (plans/archive/Runtime-Config.md §3.2): SSH's 2222 and SMTP's 2525 are taken; 22 is
    // free for a paired Git host, and 25, the mail port, stays this node's except on a front node
    let written = |name: &str| match name {
        "ssh-server@port" => "2222".to_string(),
        "smtp-server@listen-port" => "2525".to_string(),
        _ => String::new(),
    };
    assert_eq!(
        reserved_in(2525, false, written).as_deref(),
        Some("smtp-server@listen-port")
    );
    assert_eq!(reserved_in(25, false, written).as_deref(), Some("SMTP, the mail port"));
    assert_eq!(reserved_in(25, true, written), None);
    assert_eq!(reserved_in(22, false, written), None);
    // the usual ports of services whose properties are unset, and the mail relay beside an edge node
    assert_eq!(reserved(25).as_deref(), Some("smtp-server@listen-port"));
    assert_eq!(reserved(5060).as_deref(), Some("sip-server@port"));
    assert_eq!(reserved(3478).as_deref(), Some("media-server/turn-server@port"));
    assert_eq!(reserved(10025).as_deref(), Some("mail-delivery@relay-port"));
    assert_eq!(reserved(587).as_deref(), Some("mail submission"));
    // the media ranges
    assert!(reserved(20500).is_some_and(|what| what.starts_with("sip-server@rtp-ports")));
    assert!(reserved(50000).is_some_and(|what| what.starts_with("media-server/turn-server@relay-ports")));
    assert_eq!(reserved(47022), None);
}

#[test]
fn a_front_node_takes_smtp_rows_and_its_edge_set_ports_are_free() {
    let properties = |name: &str| match name {
        "smtp-server@listen-port" => "25".to_string(),
        _ => String::new(),
    };
    // a front node starts none of the edge set's listeners: their ports, set or usual, and ranges are free for a row
    for port in [25, 5060, 5222, 3478, 10025, 20500, 50000] {
        assert_eq!(reserved_in(port, true, properties), None, "{port}");
    }
    assert_eq!(
        reserved_in(443, true, properties).as_deref(),
        Some("webapp-list/webapp[webroot]@https-port")
    );
    assert_eq!(reserved_in(587, true, properties).as_deref(), Some("mail submission"));
    assert_eq!(
        reserved_in(25, false, properties).as_deref(),
        Some("smtp-server@listen-port")
    );

    // an smtp row is a front node's only
    let (ctx, facade) = open();
    super::super::conf::settings_as(ctx.factory(), super::super::NodeRole::FrontEdge);
    paired(&facade, "edge-pool", "EdgeClientActive");
    let refused = add(ctx.factory(), &facade, "47025", "edge-pool", "smtp").unwrap_err();
    assert!(refused.to_string().contains("front node's"), "{refused}");
    let (front_ctx, front_facade) = open();
    super::super::conf::settings_as(front_ctx.factory(), super::super::NodeRole::Front);
    paired(&front_facade, "edge-pool", "EdgeClientActive");
    let added = add(front_ctx.factory(), &front_facade, "47025", "edge-pool", "SMTP").unwrap();
    assert_eq!(added.tunnel_kind, "smtp");
}
