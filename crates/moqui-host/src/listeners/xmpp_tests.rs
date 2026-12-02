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
use std::time::Duration;

use moqui_core::startup::State;

use super::{skipped_at_boot, state_of, xmpp_overlaps, xmpp_wanted, EDGE_NODE};
use crate::listeners::Wanted;
use crate::xmpp::{XmppBind, XmppLive};

/// What the XMPP server wants of the conf `given` (selectors in `xmpp-server`, and the webroot's), not on an edge node.
fn wanted(given: &[(&str, &str)]) -> Wanted<XmppBind, XmppLive> {
    wanted_with(given, false, "a-decoy-key")
}

fn wanted_with(given: &[(&str, &str)], edge_node: bool, decoy_key: &str) -> Wanted<XmppBind, XmppLive> {
    let conf: HashMap<String, String> = given
        .iter()
        .map(|(name, value)| {
            let selector = if name.contains('@') {
                (*name).to_string()
            } else {
                format!("xmpp-server@{name}")
            };
            (selector, (*value).to_string())
        })
        .collect();
    xmpp_wanted(
        &|selector: &str| conf.get(selector).cloned().unwrap_or_default(),
        edge_node,
        decoy_key,
        "a-dialback-secret",
    )
}

/// On for its domain, on the written client ports.
const ON: [(&str, &str); 4] = [
    ("enabled", "true"),
    ("domain", "Chat.Example"),
    ("port", "5222"),
    ("tls-port", "5223"),
];

fn on_with(more: &[(&'static str, &'static str)]) -> (XmppBind, XmppLive) {
    let given: Vec<(&str, &str)> = ON.iter().chain(more).copied().collect();
    match wanted(&given) {
        Wanted::On { bind, in_place } => (bind, in_place),
        other => panic!("{more:?}: {other:?}"),
    }
}

/// Off while the switch is off, whatever else is set, and on a dedicated edge node; on, its domain and client ports.
#[test]
fn the_switch_decides_and_an_edge_node_runs_none() {
    assert_eq!(
        wanted(&[("domain", "chat.example"), ("port", "5222")]),
        Wanted::Off("xmpp-server@enabled is false".to_string())
    );
    assert_eq!(
        wanted_with(&ON, true, ""),
        Wanted::Off(EDGE_NODE.to_string()),
        "an edge node's tunnel ports take its clients"
    );
    let (bind, live) = on_with(&[]);
    assert_eq!(
        bind,
        XmppBind {
            domain: "chat.example".to_string(),
            rooms_domain: "rooms.chat.example".to_string(),
            upload_domain: "upload.chat.example".to_string(),
            ports: [Some(("0.0.0.0".to_string(), 5222)), Some(("0.0.0.0".to_string(), 5223)),],
            s2s: None,
        }
    );
    assert_eq!(live.upload_base_url, "https://chat.example");
    assert_eq!(live.resume_timeout, Duration::from_secs(300));
    assert!(live.problems.is_empty(), "{:?}", live.problems);
    // an empty port leaves that client port off; the TLS port binds the shared host unless it has its own
    let (bind, _) = on_with(&[("port", ""), ("host", "127.0.0.1")]);
    assert_eq!(bind.ports, [None, Some(("127.0.0.1".to_string(), 5223))]);
    let (bind, _) = on_with(&[("host", "127.0.0.1"), ("tls-host", "::1")]);
    assert_eq!(bind.ports[1], Some(("::1".to_string(), 5223)));
}

/// On with no domain it cannot run: Failed, naming it (plans/archive/Runtime-Config.md §3.2), so setting the domain while it is
/// on starts it. A client port that is not one is left closed and named, the other opening (failure tolerance); only
/// when no port that is set is one is it Failed.
#[test]
fn on_without_a_domain_or_with_no_port_that_is_one_is_failed_naming_it() {
    let Wanted::Failed(reason) = wanted(&[("enabled", "true"), ("port", "5222")]) else {
        panic!("Failed");
    };
    assert!(reason.starts_with("no xmpp-server@domain"), "{reason}");
    for bad in ["52x3", "70000"] {
        let (bind, live) = on_with(&[("tls-port", bad)]);
        assert_eq!(bind.ports, [Some(("0.0.0.0".to_string(), 5222)), None], "{bad}");
        assert_eq!(
            live.problems,
            [format!(
                "xmpp-server@tls-port {bad} is not a port; that client port is closed"
            )]
        );
    }
    let Wanted::Failed(reason) = wanted(&[
        ("enabled", "true"),
        ("domain", "chat.example"),
        ("port", "x"),
        ("tls-port", "70000"),
    ]) else {
        panic!("Failed");
    };
    assert_eq!(
        reason,
        "xmpp-server@port x is not a port; xmpp-server@tls-port 70000 is not a port"
    );
    // a port left empty is no port set: the other one alone decides
    let Wanted::Failed(reason) = wanted(&[("enabled", "true"), ("domain", "chat.example"), ("tls-port", "52x3")])
    else {
        panic!("Failed");
    };
    assert_eq!(reason, "xmpp-server@tls-port 52x3 is not a port");
}

/// At boot it is left out only when every client port it sets was busy at the start check; with one free it starts,
/// and the busy one is named on its row and opened by a later pass.
#[test]
fn the_boot_skips_it_only_when_every_port_set_was_busy() {
    let (bind, _) = on_with(&[]);
    assert_eq!(skipped_at_boot(&bind, &[]), None);
    assert_eq!(skipped_at_boot(&bind, &[5223]), None, "5222 is free");
    assert_eq!(
        skipped_at_boot(&bind, &[5222, 5223]).as_deref(),
        Some("ports 5222 and 5223 were busy at the start check")
    );
    let (one, _) = on_with(&[("tls-port", "")]);
    assert_eq!(
        skipped_at_boot(&one, &[5222]).as_deref(),
        Some("port 5222 was busy at the start check")
    );
    let (none, _) = on_with(&[("port", ""), ("tls-port", "")]);
    assert_eq!(skipped_at_boot(&none, &[5222]), None, "the WebSocket and tunnels alone");
}

/// The domain, the rooms' and uploads' domains and the client ports are what a node is started for; the limits, the
/// times, TURN for XMPP, the decoy key and the upload base and size apply in place.
#[test]
fn the_domain_and_ports_need_a_new_node_and_the_rest_applies_in_place() {
    let (bind, live) = on_with(&[]);
    for more in [
        ("resume-seconds", "60"),
        ("fast-token-days", "7"),
        ("turn-enabled", "true"),
        ("routed-rate", "5"),
        ("routed-burst", "50"),
        ("xmpp-server/upload@url", "https://files.chat.example/"),
        ("xmpp-server/upload@max-bytes", "1048576"),
        ("webapp-list/webapp[webroot]@https-port", "8443"),
    ] {
        let (same, changed) = on_with(&[more]);
        assert_eq!(same, bind, "{more:?} needs no new node");
        assert_ne!(changed, live, "{more:?} is a setting in place");
    }
    let (_, live) = on_with(&[("xmpp-server/upload@url", "https://files.chat.example/")]);
    assert_eq!(live.upload_base_url, "https://files.chat.example");
    let (_, live) = on_with(&[("webapp-list/webapp[webroot]@https-port", "8443")]);
    assert_eq!(live.upload_base_url, "https://chat.example:8443");
    let decoy = match wanted_with(&ON, false, "another-key") {
        Wanted::On { bind: same, in_place } => {
            assert_eq!(same, bind);
            in_place
        }
        other => panic!("{other:?}"),
    };
    assert_ne!(decoy, live, "a new decoy key is a setting in place");
    assert!(
        !format!("{decoy:?}").contains("another-key"),
        "the key is never printed"
    );
    for (more, what) in [
        (("domain", "other.example"), "domain"),
        (("rooms-domain", "muc.chat.example"), "rooms"),
        (("upload-domain", "files.chat.example"), "uploads"),
        (("port", "5299"), "port"),
        (("host", "127.0.0.1"), "host"),
        (("tls-port", ""), "tls-port"),
    ] {
        assert_ne!(on_with(&[more]).0, bind, "{what} needs a new node");
    }
}

/// A number that is not one is named, and its default is used; a time is held to its range.
#[test]
fn a_number_that_is_not_one_takes_its_default_and_is_named() {
    let (_, live) = on_with(&[
        ("resume-seconds", "soon"),
        ("routed-rate", "NaN"),
        ("fast-token-days", "9999"),
    ]);
    assert_eq!(live.resume_timeout, Duration::from_secs(300));
    assert_eq!(live.routed_rate, moqui_xmpp::registry::ROUTED_RATE);
    assert_eq!(live.fast_token_lifetime, Duration::from_secs(365 * 86_400));
    assert_eq!(live.problems.len(), 2, "{:?}", live.problems);
    assert!(live.problems[0].starts_with("xmpp-server@resume-seconds soon"));
    let at = |text: &str| Some(text.parse::<SocketAddr>().unwrap());
    let State::On(text) = state_of(
        [at("127.0.0.1:5222"), None],
        None,
        "chat.example",
        &live,
        &["xmpp-server@tls-port did not open: busy".to_string()],
    ) else {
        panic!("On");
    };
    assert!(
        text.starts_with("tcp 127.0.0.1:5222 STARTTLS, for chat.example; xmpp-server@resume-seconds soon"),
        "{text}"
    );
    assert!(text.ends_with("; xmpp-server@tls-port did not open: busy"), "{text}");
}

/// A new node binds before the old stops unless one of its client ports is one the old holds.
#[test]
fn a_new_node_overlaps_the_old_only_on_a_port_it_holds() {
    let (bind, _) = on_with(&[("host", "127.0.0.1")]);
    let (moved, _) = on_with(&[("host", "127.0.0.1"), ("port", "5299"), ("tls-port", "5298")]);
    assert!(!xmpp_overlaps(&bind, &moved), "other ports bind first");
    let (renamed, _) = on_with(&[("host", "127.0.0.1"), ("domain", "other.example")]);
    assert!(
        xmpp_overlaps(&bind, &renamed),
        "the same ports: the old node stops first"
    );
    let (everywhere, _) = on_with(&[("port", "5299"), ("tls-port", "5223")]);
    assert!(xmpp_overlaps(&bind, &everywhere), "every address takes 5223 too");
    let (kernel, _) = on_with(&[("port", "0"), ("tls-port", "")]);
    assert!(
        !xmpp_overlaps(&kernel, &kernel),
        "a port the kernel picks never collides"
    );
}
