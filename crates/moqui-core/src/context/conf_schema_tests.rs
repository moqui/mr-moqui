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

use moqui_lib::node::MNode;

use super::{keying, unit, Key};

#[test]
fn keying_follows_the_units_and_takes_an_unknown_element_as_single() {
    assert_eq!(keying(&["webapp-list", "webapp"]), Key::By(&["name"]));
    assert_eq!(
        keying(&["webapp-list", "webapp", "response-header"]),
        Key::By(&["type", "name"])
    );
    assert_eq!(keying(&["entity-facade", "load-data"]), Key::Sequence);
    assert_eq!(keying(&["ssh-server"]), Key::Single);
    assert_eq!(keying(&["pass"]), Key::Single);
    assert_eq!(keying(&["webapp-list", "webapp", "no-such-child"]), Key::Single);
    assert!(unit(&["llm-facade", "endpoint", "header"]).is_some());
    assert!(unit(&["nothing"]).is_none());
}

/// Every element the default conf repeats under one parent is keyed or a sequence in the schema, so an environment
/// name never takes the first of several by accident (plans/archive/Conf-Paths.md §1).
#[test]
fn every_repeated_element_of_the_default_conf_is_keyed_or_a_sequence() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/base/framework/conf/MoquiDefaultConf.xml"
    );
    let conf = MNode::parse_file(path).unwrap();
    let mut missing = Vec::new();
    walk(&conf, &mut Vec::new(), &mut missing);
    assert!(
        missing.is_empty(),
        "repeated with no key in the conf schema: {missing:?}"
    );
}

fn walk(node: &MNode, path: &mut Vec<String>, missing: &mut Vec<String>) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for child in node.children() {
        *counts.entry(child.name()).or_default() += 1;
    }
    for child in node.children() {
        path.push(child.name());
        let names: Vec<&str> = path.iter().map(String::as_str).collect();
        if counts[&child.name()] > 1 && keying(&names) == Key::Single {
            let joined = names.join("/");
            if !missing.contains(&joined) {
                missing.push(joined);
            }
        }
        walk(&child, path, missing);
        path.pop();
    }
}

/// The settings the review's fixes read on each use are live, though their elements restart (SEC-TLS-101, SEC-DAT-84).
#[test]
fn settings_read_on_each_use_are_live() {
    let live = |path: &[&str], attr: &str| unit(path).expect("a unit").attr_class(attr) == super::Class::Live;
    assert!(live(&["tools"], "external-database-private-network"));
    assert!(live(&["tools"], "database-audit-days"));
    assert!(live(&["search-facade"], "query-timeout-seconds"));
    assert!(live(&["search-facade"], "query-max-clauses"));
    assert!(!live(&["search-facade"], "backend"));
}

/// The web listeners' switches, ports and addresses apply while the server runs: the listener registry's hook binds
/// them again (plans/archive/Runtime-Config.md §3.3, RC2); the ports of the URLs the server writes still wait for a restart.
#[test]
fn the_web_listener_settings_apply_through_the_listeners_hook() {
    let webapp = unit(&["webapp-list", "webapp"]).expect("the webapp unit");
    assert_eq!(super::Group::Listeners.name(), "listeners");
    for setting in [
        "http-listen-enabled",
        "http-listen-port",
        "https-listen-enabled",
        "https-listen-port",
        "http-bind",
        "grpc-listen-enabled",
        "grpc-listen-port",
        "grpc-listen-bind",
    ] {
        assert_eq!(webapp.attr_class(setting), super::LISTENERS, "{setting}");
    }
    assert_eq!(webapp.attr_class("http-port"), super::LISTENER);
    assert_eq!(webapp.attr_class("http-host"), super::Class::Live);
}

/// The cluster port's switch, port and address apply while the server runs (plans/archive/Runtime-Config.md §3.5, RC6), and
/// the lone check's interval is read on each pass; the rest of `cluster-member` still waits for a restart.
#[test]
fn the_cluster_port_settings_apply_through_the_listeners_hook() {
    let cluster = unit(&["cluster-member"]).expect("the cluster-member unit");
    for setting in ["listen", "https-port", "bind-address"] {
        assert_eq!(cluster.attr_class(setting), super::LISTENERS, "{setting}");
    }
    assert_eq!(cluster.attr_class("lone-check-seconds"), super::Class::Live);
    for setting in ["base-url", "transport", "protocol"] {
        assert_eq!(cluster.attr_class(setting), super::BOOT, "{setting}");
    }
}

/// The SMTP listener's settings apply while the server runs, and the edge node's conf tunnel ports and their hosts
/// (plans/archive/Runtime-Config.md RC8); the rest of `edge` still waits for a restart.
#[test]
fn the_smtp_and_edge_tunnel_settings_apply_through_the_listeners_hook() {
    let smtp = unit(&["smtp-server"]).expect("the smtp-server unit");
    for setting in [
        "enabled",
        "listen-port",
        "listen-host",
        "allowed-addresses",
        "starttls",
        "hostname",
        "internet",
    ] {
        assert_eq!(smtp.attr_class(setting), super::LISTENERS, "{setting}");
    }
    assert_eq!(smtp.attr_class("arc-trusted-sealers"), super::Class::Live);
    let edge = unit(&["edge"]).expect("the edge unit");
    for setting in [
        "ssh-tunnel-port",
        "ssh-tunnel-host",
        "xmpp-port",
        "xmpp-tls-port",
        "xmpp-host",
        "xmpp-s2s-port",
        "xmpp-s2s-host",
    ] {
        assert_eq!(edge.attr_class(setting), super::LISTENERS, "{setting}");
    }
    assert_eq!(edge.attr_class("ssh-tunnels"), super::EDGE);
    // the EdgePort rows' ports follow it, as they follow the other two hosts
    assert_eq!(edge.attr_class("smtp-tunnel-host"), super::Class::Live);
}

/// The XMPP server's switch, domain, client ports and the settings its node takes in place apply while the server runs
/// (plans/archive/Runtime-Config.md RC8); the caps its services read at each call are live, the WebSocket switch is the
/// `routes` group's, read on each request of `/xmpp-websocket` (RC9), and the unbuilt s2s port still waits for a
/// restart.
#[test]
fn the_xmpp_settings_apply_through_the_listeners_hook() {
    let xmpp = unit(&["xmpp-server"]).expect("the xmpp-server unit");
    for setting in [
        "enabled",
        "domain",
        "rooms-domain",
        "upload-domain",
        "port",
        "host",
        "tls-port",
        "tls-host",
        "resume-seconds",
        "fast-token-days",
        "turn-enabled",
        "routed-rate",
        "routed-burst",
        "scram-decoy-key",
    ] {
        assert_eq!(xmpp.attr_class(setting), super::LISTENERS, "{setting}");
    }
    for setting in [
        "pep-max-bytes",
        "block-max-jids",
        "push-max-registrations",
        "turn-per-hour",
    ] {
        assert_eq!(xmpp.attr_class(setting), super::Class::Live, "{setting}");
    }
    assert_eq!(xmpp.attr_class("websocket-enabled"), super::ROUTES);
    // federation's settings are what a node starts for: a change starts it again (plans/archive/JMP-Chat.md §4.2)
    for setting in [
        "s2s-enabled",
        "s2s-port",
        "s2s-host",
        "dialback-secret",
        "s2s-rate",
        "s2s-require-valid-certs",
        "s2s-through-edge",
    ] {
        assert_eq!(xmpp.attr_class(setting), super::LISTENERS, "{setting}");
    }
    // an attribute the catalog does not name has the unit's restart class
    assert!(matches!(xmpp.attr_class("no-such-setting"), super::Class::Restart(_)));
    let upload = unit(&["xmpp-server", "upload"]).expect("the xmpp-server/upload unit");
    for setting in ["url", "max-bytes"] {
        assert_eq!(upload.attr_class(setting), super::LISTENERS, "{setting}");
    }
    assert_eq!(upload.attr_class("seconds"), super::Class::Live);
}

/// Call media's, TURN's and the SIP engine's settings apply while the server runs (plans/archive/Runtime-Config.md RC8): each the
/// listener registry starts again or applies in place goes through the listeners' hook; what the services read at each
/// call (cascading, TURN's credential hours and external servers, a local node's caps on its edge node's blocks) is
/// live; an attribute the catalog does not name still waits for a restart.
#[test]
fn the_call_media_turn_and_sip_settings_apply_through_the_listeners_hook() {
    use super::{attribute_class, Class, LISTENERS};
    let media = unit(&["media-server"]).expect("the media-server unit");
    for setting in ["enabled", "port", "host", "tcp-port", "public-address"] {
        assert_eq!(media.attr_class(setting), LISTENERS, "{setting}");
    }
    assert_eq!(media.attr_class("cascade-enabled"), Class::Live);
    assert!(matches!(media.attr_class("not-an-attribute"), Class::Restart(_)));
    let turn = ["media-server", "turn-server"];
    for setting in [
        "enabled",
        "port",
        "tls-port",
        "tls443-host",
        "host",
        "public-host",
        "relay-ports",
        "auth-secret",
        "max-allocations",
        "max-kbps",
        "allowed-peers",
    ] {
        assert_eq!(attribute_class(&turn, setting), LISTENERS, "{setting}");
    }
    for setting in ["credential-hours", "external-urls"] {
        assert_eq!(attribute_class(&turn, setting), Class::Live, "{setting}");
    }
    let sip = unit(&["sip-server"]).expect("the sip-server unit");
    for setting in [
        "enabled",
        "port",
        "host",
        "tls-port",
        "tls-host",
        "tls-ca-file",
        "rtp-ports",
        "rtp-host",
        "public-address",
        "domain",
        "md5-digest",
    ] {
        assert_eq!(sip.attr_class(setting), LISTENERS, "{setting}");
    }
    assert!(matches!(sip.attr_class("not-an-attribute"), Class::Restart(_)));
    let limits = ["sip-server", "limits"];
    for setting in ["request-rate", "max-connections", "unauthenticated-seconds"] {
        assert_eq!(attribute_class(&limits, setting), LISTENERS, "{setting}");
    }
    for setting in ["edge-blocks-per-hour", "edge-alerts-per-hour"] {
        assert_eq!(attribute_class(&limits, setting), Class::Live, "{setting}");
    }
    // the registrar is the user agent's, made at its start: no longer read live
    for setting in ["enabled", "min-expires", "nat-expires"] {
        assert_eq!(
            attribute_class(&["sip-server", "registrar"], setting),
            LISTENERS,
            "{setting}"
        );
    }
}

/// The switch of each service carried on a web listener applies while the server runs (plans/archive/Runtime-Config.md §3.8,
/// RC9): its routes read it on each request and the `routes` hook ends what one turned off held open; the OTLP
/// receiver's are the listeners' too, since the gRPC listener opens its own port while a service is on, and SSH's are
/// SSH's (§3.4). What else the elements hold keeps its class.
#[test]
fn the_switches_of_the_services_carried_on_a_listener_apply_while_the_server_runs() {
    use super::{attribute_class, Class, Group, LISTENER, LISTENERS, LLM, ROUTES};
    assert_eq!(Group::Routes.name(), "routes");
    for service in crate::listeners::SUB_SERVICES {
        let path = moqui_lib::node::path::AttrPath::parse(service.selector).unwrap();
        let elements: Vec<&str> = path.steps.iter().map(|step| step.element.as_str()).collect();
        let class = attribute_class(&elements, &path.attribute);
        let expected = if service.listeners == ["SSH"] || service.selector.starts_with("telemetry/receiver@") {
            LISTENERS
        } else {
            ROUTES
        };
        assert_eq!(class, expected, "{}", service.selector);
    }
    let endpoint = ["webapp-list", "webapp", "endpoint"];
    assert_eq!(attribute_class(&endpoint, "timeout"), Class::Live);
    assert_eq!(attribute_class(&endpoint, "rooms"), Class::Live);
    assert_eq!(super::element_class(&endpoint), ROUTES, "an endpoint added whole");
    assert_eq!(attribute_class(&["llm-facade", "mcp"], "protocol-version"), LLM);
    assert_eq!(attribute_class(&["llm-facade", "a2a"], "public-url"), LLM);
    assert_eq!(attribute_class(&["llm-facade", "a2a", "security"], "bearer"), LLM);
    assert_eq!(attribute_class(&["llm-facade", "gateway"], "timeout-seconds"), LLM);
    assert_eq!(attribute_class(&["git-server"], "max-concurrent"), LISTENER);
    assert_eq!(attribute_class(&["git-server"], "max-request"), Class::Live);
    assert_eq!(attribute_class(&["dav-server"], "max-file"), Class::Live);
    assert_eq!(attribute_class(&["channels"], "webhook-max-bytes"), Class::Live);
    assert!(matches!(
        attribute_class(&["telemetry", "receiver"], "concurrent-requests"),
        Class::Restart(_)
    ));
    assert!(matches!(
        attribute_class(&["xmpp-server"], "no-such-setting"),
        Class::Restart(_)
    ));
    // the PASS authority's gRPC stays restart-class (RC9 audit)
    assert_eq!(attribute_class(&["pass-authority"], "grpc-enabled"), LISTENER);
}

/// `attribute_class` walks the catalog as the reload's diff does: a keyed unit's own class, an attribute's class in
/// its unit, the nearest unit's class for an element no unit names, and a component's class at the top.
#[test]
fn attribute_class_walks_the_catalog_as_the_diff_does() {
    use super::{attribute_class, Class, Group, COMPONENT, LISTENER, LISTENERS, UNKNOWN};
    let webapp = ["webapp-list", "webapp"];
    assert_eq!(attribute_class(&webapp, "https-listen-port"), LISTENERS);
    assert_eq!(attribute_class(&webapp, "http-port"), LISTENER);
    assert_eq!(attribute_class(&webapp, "http-host"), Class::Live);
    // a keyed unit below it
    let rate_limit = ["webapp-list", "webapp", "web-protection", "rate-limit"];
    assert_eq!(
        attribute_class(&rate_limit, "limit"),
        Class::Apply(Group::WebProtection)
    );
    // an element no unit names is its parent unit's content: that unit's class, not the class of an attribute of the
    // same name on the unit's own element
    assert_eq!(
        attribute_class(
            &["webapp-list", "webapp", "web-protection", "rate-limit", "note"],
            "text"
        ),
        Class::Apply(Group::WebProtection)
    );
    assert_eq!(
        attribute_class(&["webapp-list", "webapp", "no-unit", "deeper"], "https-listen-port"),
        Class::Live
    );
    assert_eq!(attribute_class(&["ssh-server"], "port"), LISTENERS);
    assert_eq!(attribute_class(&["ssh-server"], "sftp-root"), LISTENER);
    // a top-level element no unit names is a component's settings
    assert_eq!(attribute_class(&["pass"], "backend-url"), COMPONENT);
    assert_eq!(attribute_class(&["pass", "inner"], "backend-url"), COMPONENT);
    assert_eq!(attribute_class(&[], "anything"), UNKNOWN);
}
