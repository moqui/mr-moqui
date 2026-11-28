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

use super::{sip_wanted, skipped_at_boot, state_of, Sip, MEDIA_OFF};
use crate::listeners::{Listener, Wanted};
use crate::sip::SipSettings;

/// What the SIP engine wants of the conf `given` (selectors in `sip-server`, or whole), with call media running or not,
/// not on a front node.
fn wanted(given: &[(&str, &str)], media_running: bool) -> Wanted<SipSettings, ()> {
    let conf: HashMap<String, String> = given
        .iter()
        .map(|(name, value)| {
            let selector = if name.contains('@') {
                (*name).to_string()
            } else {
                format!("sip-server@{name}")
            };
            (selector, (*value).to_string())
        })
        .collect();
    sip_wanted(
        &|selector: &str| conf.get(selector).cloned().unwrap_or_default(),
        false,
        media_running,
    )
}

/// On, on the written port.
const ON: [(&str, &str); 2] = [("enabled", "true"), ("port", "5060")];

fn on_with(more: &[(&'static str, &'static str)]) -> SipSettings {
    let given: Vec<(&str, &str)> = ON.iter().chain(more).copied().collect();
    match wanted(&given, true) {
        Wanted::On { bind, .. } => bind,
        other => panic!("{more:?}: {other:?}"),
    }
}

/// Off while the switch is off; on with call media off it is Failed naming it (plans/Runtime-Config.md §3.2), and on with
/// call media its settings.
#[test]
fn the_switch_decides_and_it_needs_call_media() {
    assert_eq!(
        wanted(&[("enabled", "false"), ("port", "5060")], true),
        Wanted::Off("sip-server@enabled is false".to_string())
    );
    assert_eq!(wanted(&ON, false), Wanted::Failed(MEDIA_OFF.to_string()));
    let settings = on_with(&[]);
    assert_eq!(
        settings.listen.map(|listen| listen.to_string()).as_deref(),
        Some("127.0.0.1:5060")
    );
    // a front node runs none
    let front = sip_wanted(&|_: &str| "true".to_string(), true, true);
    assert_eq!(front, Wanted::Off(moqui_core::edge::FRONT_ONLY.to_string()));
}

/// Every setting it reads is one its user agent takes at its start, so each is part of its bind: the realm, a flood cap
/// and the registrar's limits start the engine again, as a port does.
#[test]
fn every_setting_starts_the_engine_again() {
    let base = on_with(&[]);
    for more in [
        ("domain", "sip.example.com"),
        ("sip-server/limits@request-rate", "5"),
        ("sip-server/registrar@enabled", "true"),
        ("rtp-ports", "21000-21999"),
        ("port", "5062"),
    ] {
        assert_ne!(on_with(&[more]), base, "{more:?}");
    }
    let sip = Sip::new();
    assert!(
        sip.overlaps(&base, &on_with(&[("port", "5062")])),
        "the old engine stops first"
    );
    assert!(sip.live());
}

/// On but unable to run is Failed naming it: no port set, every address bound with no public address, RTP ports that
/// are no range.
#[test]
fn on_but_unable_to_run_is_failed_naming_it() {
    let Wanted::Failed(none) = wanted(&[("enabled", "true"), ("port", "")], true) else {
        panic!("no port");
    };
    assert!(none.contains("sip-server@port"), "{none}");
    let Wanted::Failed(every) = wanted(&[("enabled", "true"), ("port", "5060"), ("host", "0.0.0.0")], true) else {
        panic!("every address");
    };
    assert!(every.contains("sip-server@public-address"), "{every}");
    let Wanted::Failed(rtp) = wanted(&[("enabled", "true"), ("port", "5060"), ("rtp-ports", "20000")], true) else {
        panic!("RTP ports");
    };
    assert!(rtp.contains("sip-server@rtp-ports"), "{rtp}");
}

/// The boot leaves it out only when every listener was busy (the port's UDP and TCP, and TLS).
#[test]
fn the_boot_skips_it_only_when_every_listener_was_busy() {
    let settings = on_with(&[]);
    assert_eq!(skipped_at_boot(&settings, &[5060]), None);
    assert_eq!(
        skipped_at_boot(&settings, &[5060, 5060]).as_deref(),
        Some("port 5060 was busy at the start check")
    );
    let tls = on_with(&[("tls-port", "5061")]);
    assert_eq!(skipped_at_boot(&tls, &[5060, 5060]), None);
}

/// The row names each listener, and one that did not open.
#[test]
fn its_row_names_its_listeners_and_one_that_did_not_open() {
    let bound = moqui_sip::ua::Bound {
        udp: Some("127.0.0.1:5060".parse().unwrap()),
        tcp: Some("127.0.0.1:5060".parse().unwrap()),
        tls: None,
    };
    assert_eq!(
        state_of(&bound, &["sip-server@tls-port 5061 did not open: no certificate".to_string()]),
        State::On(
            "udp 127.0.0.1:5060, tcp 127.0.0.1:5060; sip-server@tls-port 5061 did not open: no certificate, which opens \
             when SIP starts again"
                .to_string()
        )
    );
}
