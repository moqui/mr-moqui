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

use std::net::SocketAddr;

use super::{addresses_allowed, decide, parse_head, Decision, Target};
use crate::browser_worker::protocol::Policy;

fn policy(external: bool, allow: &[&str], block: &[&str]) -> Policy {
    Policy {
        origins: vec![
            "https://moqui.example.com".into(),
            "https://localhost:8443".into(),
            "http://10.0.0.5:8080".into(),
        ],
        external,
        allow: allow.iter().map(|s| (*s).to_string()).collect(),
        block: block.iter().map(|s| (*s).to_string()).collect(),
    }
}

/// plans/archive/Assist-Presenter.md §2.9: the server's origins always, internal only by default, then the lists and
/// ports.
#[test]
fn decisions_by_origin_policy_lists_and_port() {
    let off = policy(false, &[], &[]);
    let on = policy(true, &[], &["ads.example"]);
    let listed = policy(true, &["vendor.example"], &[]);
    let cases: [(&Policy, &str, u16, Decision); 16] = [
        (&off, "moqui.example.com", 443, Decision::Origin),
        (&off, "MOQUI.example.com.", 443, Decision::Origin),
        (&off, "localhost", 8443, Decision::Origin),
        (&off, "10.0.0.5", 8080, Decision::Origin),
        (
            &off,
            "localhost",
            8444,
            Decision::Refused("only this server's own apps are open to the presenter"),
        ),
        (
            &off,
            "moqui.example.com",
            80,
            Decision::Refused("only this server's own apps are open to the presenter"),
        ),
        (
            &off,
            "example.org",
            443,
            Decision::Refused("only this server's own apps are open to the presenter"),
        ),
        (&on, "example.org", 443, Decision::External),
        (&on, "example.org", 80, Decision::External),
        (
            &on,
            "example.org",
            8080,
            Decision::Refused("only ports 80 and 443 are open on external sites"),
        ),
        (
            &on,
            "ads.example",
            443,
            Decision::Refused("this site is blocked for the presenter"),
        ),
        (
            &on,
            "x.ads.example",
            443,
            Decision::Refused("this site is blocked for the presenter"),
        ),
        (&on, "notads.example", 443, Decision::External),
        (&listed, "vendor.example", 443, Decision::External),
        (&listed, "www.vendor.example", 443, Decision::External),
        (
            &listed,
            "other.example",
            443,
            Decision::Refused("this site is not on the presenter's allow list"),
        ),
    ];
    for (policy, host, port, expected) in cases {
        assert_eq!(decide(policy, host, port), expected, "{host}:{port}");
    }
    assert_eq!(decide(&off, "", 443), Decision::Refused("no host"));
}

#[test]
fn an_external_host_needs_every_address_public() {
    let public: SocketAddr = "93.184.216.34:443".parse().unwrap();
    let private: SocketAddr = "10.1.2.3:443".parse().unwrap();
    let metadata: SocketAddr = "169.254.169.254:80".parse().unwrap();
    let loopback6: SocketAddr = "[::1]:443".parse().unwrap();
    assert!(addresses_allowed(&[public]));
    assert!(!addresses_allowed(&[public, private]));
    assert!(!addresses_allowed(&[metadata]));
    assert!(!addresses_allowed(&[loopback6]));
    assert!(!addresses_allowed(&[]));
}

#[test]
fn heads_become_tunnels_or_origin_form_requests() {
    assert_eq!(
        parse_head(b"CONNECT example.org:443 HTTP/1.1\r\nHost: example.org:443\r\n\r\n").unwrap(),
        Target::Tunnel {
            host: "example.org".into(),
            port: 443
        }
    );
    assert_eq!(
        parse_head(b"CONNECT [2001:db8::1]:8443 HTTP/1.1\r\n\r\n").unwrap(),
        Target::Tunnel {
            host: "2001:db8::1".into(),
            port: 8443
        }
    );
    let Target::Plain { host, port, head } = parse_head(
        b"GET http://example.org/a/b?c=1 HTTP/1.1\r\nHost: example.org\r\nProxy-Connection: keep-alive\r\nAccept: */*\r\n\r\n",
    )
    .unwrap() else {
        panic!("not plain");
    };
    assert_eq!((host.as_str(), port), ("example.org", 80));
    assert_eq!(
        String::from_utf8(head).unwrap(),
        "GET /a/b?c=1 HTTP/1.1\r\nHost: example.org\r\nAccept: */*\r\nConnection: close\r\n\r\n"
    );
    assert!(parse_head(b"GET /relative HTTP/1.1\r\n\r\n").is_err());
    assert!(parse_head(b"GET ftp://example.org/ HTTP/1.1\r\n\r\n").is_err());
    assert!(parse_head(b"CONNECT example.org:x HTTP/1.1\r\n\r\n").is_err());
}
