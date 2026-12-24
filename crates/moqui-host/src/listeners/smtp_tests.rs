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

use moqui_core::startup::State;

use super::{smtp_wanted, state_of};
use crate::listeners::Wanted;
use crate::smtp::{SmtpBind, SmtpConfig, SmtpTls};

fn wanted(given: &[(&str, &str)]) -> Wanted<SmtpBind, SmtpConfig> {
    let conf: HashMap<String, String> = given
        .iter()
        .map(|(name, value)| (format!("smtp-server@{name}"), (*value).to_string()))
        .collect();
    smtp_wanted(
        &|selector: &str| conf.get(selector).cloned(),
        false,
        false,
        "www.example.com",
    )
}

/// A listener behind a gateway on this host, on its written port.
const ON: [(&str, &str); 3] = [
    ("enabled", "true"),
    ("listen-port", "2525"),
    ("allowed-addresses", "127.0.0.1"),
];

fn on_with(more: &[(&'static str, &'static str)]) -> (SmtpBind, SmtpConfig) {
    let given: Vec<(&str, &str)> = ON.iter().chain(more).copied().collect();
    match wanted(&given) {
        Wanted::On { bind, in_place } => (bind, in_place),
        other => panic!("{more:?}: {other:?}"),
    }
}

/// Off while the switch is off, whatever else is set, and on a front node; on, its address and protocol and its
/// STARTTLS certificate need a new bind and the rest of the reading applies in place.
#[test]
fn the_switch_decides_and_the_address_protocol_and_certificate_need_a_new_bind() {
    assert_eq!(
        wanted(&[("listen-port", "2525"), ("allowed-addresses", "127.0.0.1")]),
        Wanted::Off("smtp-server@enabled is false".to_string())
    );
    let front = smtp_wanted(&|_| Some("true".to_string()), true, false, "");
    assert_eq!(front, Wanted::Off(moqui_core::edge::FRONT_ONLY.to_string()));
    let (bind, config) = on_with(&[]);
    assert_eq!(
        bind,
        SmtpBind {
            host: "127.0.0.1".to_string(),
            port: 2525,
            lmtp: false,
            tls: None,
        }
    );
    assert_eq!(
        config.hostname, "www.example.com",
        "the webroot's host while hostname is empty"
    );
    // what applies to the next session leaves the bind as it is
    for more in [
        ("allowed-addresses", "10.0.0.0/8"),
        ("hostname", "mx.example.com"),
        ("authserv-id", "gw.example.com"),
        ("max-connections", "5"),
        ("proxy-protocol", "true"),
        ("proxy-addresses", "127.0.0.2"),
        ("plus-separator", "-"),
        ("dsn", "true"),
    ] {
        let (moved, changed) = on_with(&[more]);
        assert_eq!(moved, bind, "{more:?} needs no new bind");
        assert_ne!(changed, config, "{more:?} is a setting in place");
    }
    // what does not
    assert_eq!(on_with(&[("listen-port", "2526")]).0.port, 2526);
    assert_eq!(on_with(&[("listen-host", "0.0.0.0")]).0.host, "0.0.0.0");
    assert!(on_with(&[("protocol", "lmtp")]).0.lmtp);
    let (secure, _) = on_with(&[("starttls", "true"), ("hostname", "mx.example.com")]);
    assert_eq!(
        secure.tls,
        Some(SmtpTls {
            cert_file: String::new(),
            key_file: String::new(),
            cert_name: "mx.example.com".to_string(),
        }),
        "a certificate of runtime/cert by the hostname"
    );
    let (files, _) = on_with(&[
        ("starttls", "true"),
        ("hostname", "mx.example.com"),
        ("tls-cert-file", "cert/mx.crt"),
        ("tls-key-file", "cert/mx.key"),
    ]);
    let tls = files.tls.expect("STARTTLS");
    assert_eq!((tls.cert_file.as_str(), tls.cert_name.as_str()), ("cert/mx.crt", ""));
    // internet mode offers STARTTLS unless starttls says otherwise, so turning it on binds again
    assert!(on_with(&[("internet", "true")]).0.tls.is_some());
}

/// On but missing what it needs, or with a setting that is wrong, it is Failed naming it (plans/archive/Runtime-Config.md
/// §3.2), not off.
#[test]
fn on_without_what_it_needs_is_failed_naming_it() {
    for (given, named) in [
        (
            vec![("enabled", "true"), ("listen-port", "2525")],
            "smtp-server@allowed-addresses is empty",
        ),
        (
            vec![
                ("enabled", "true"),
                ("listen-port", "2525"),
                ("allowed-addresses", "gateway"),
            ],
            "smtp-server@allowed-addresses",
        ),
        (
            vec![
                ("enabled", "true"),
                ("listen-port", "x"),
                ("allowed-addresses", "127.0.0.1"),
            ],
            "smtp-server@listen-port",
        ),
        (
            ON.iter().copied().chain([("protocol", "imap")]).collect(),
            "protocol imap is not smtp or lmtp",
        ),
        (
            ON.iter().copied().chain([("require-tls", "true")]).collect(),
            "require-tls is on but starttls is off",
        ),
        (
            vec![
                ("enabled", "true"),
                ("listen-port", "25"),
                ("internet", "true"),
                ("proxy-protocol", "true"),
            ],
            "set smtp-server@proxy-addresses",
        ),
    ] {
        let Wanted::Failed(reason) = wanted(&given) else {
            panic!("{given:?} is Failed");
        };
        assert!(reason.contains(named), "{given:?}: {reason}");
    }
    // internet mode needs no allow-list: it takes mail from any address
    assert!(matches!(
        wanted(&[("enabled", "true"), ("listen-port", "25"), ("internet", "true")]),
        Wanted::On { .. }
    ));
}

/// With PROXY on the proxies are those named, in internet mode too; with none named they are the allow-list's.
#[test]
fn the_proxies_are_those_named_else_the_allow_list() {
    let nets = |list: &str| crate::smtp::AllowedNet::parse(list).map(|net| vec![net]).unwrap();
    let (_, shared) = on_with(&[("proxy-protocol", "true")]);
    assert_eq!(shared.proxies, nets("127.0.0.1"));
    let (_, named) = on_with(&[("proxy-protocol", "true"), ("proxy-addresses", "10.8.0.1")]);
    assert_eq!((named.proxies, named.allowed), (nets("10.8.0.1"), nets("127.0.0.1")));
    let (_, internet) = on_with(&[
        ("internet", "true"),
        ("allowed-addresses", ""),
        ("proxy-protocol", "true"),
        ("proxy-addresses", "10.8.0.1"),
    ]);
    assert_eq!(internet.proxies, nets("10.8.0.1"));
}

/// A bind kept after a STARTTLS certificate did not load offers no STARTTLS: its row says so, and that `require-tls`
/// is not in force there (the session refuses no MAIL with 530 on it); a bind that offers STARTTLS says nothing more.
#[test]
fn a_bind_without_starttls_says_require_tls_is_not_in_force() {
    let (_, config) = on_with(&[
        ("starttls", "true"),
        ("require-tls", "true"),
        ("hostname", "mx.example.com"),
    ]);
    let address: std::net::SocketAddr = "127.0.0.1:2525".parse().unwrap();
    let kept = state_of(address, &config, false);
    assert!(kept.detail().contains("require-tls is not in force"), "{kept:?}");
    assert!(kept.detail().contains("STARTTLS is not offered"), "{kept:?}");
    assert_eq!(
        state_of(address, &config, true),
        State::On("tcp 127.0.0.1:2525".to_string())
    );
    let (_, plain) = on_with(&[]);
    assert_eq!(
        state_of(address, &plain, false),
        State::On("tcp 127.0.0.1:2525".to_string())
    );
}
