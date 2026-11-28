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

use super::{media_wanted, skipped_at_boot, state_of, CallMedia};
use crate::listeners::{Listener, Wanted};
use crate::rtc::MediaConfig;

/// What call media wants of the conf `given` (selectors in `media-server`), not on a front node.
fn wanted(given: &[(&str, &str)]) -> Wanted<MediaConfig, ()> {
    wanted_with(given, false)
}

fn wanted_with(given: &[(&str, &str)], front_only: bool) -> Wanted<MediaConfig, ()> {
    let conf: HashMap<String, String> = given
        .iter()
        .map(|(name, value)| (format!("media-server@{name}"), (*value).to_string()))
        .collect();
    media_wanted(
        &|selector: &str| conf.get(selector).cloned().unwrap_or_default(),
        front_only,
    )
}

fn on(given: &[(&str, &str)]) -> MediaConfig {
    match wanted(given) {
        Wanted::On { bind, .. } => bind,
        other => panic!("{given:?}: {other:?}"),
    }
}

/// Off while the switch is off, whatever its port, and on a front node; on, its bind, which every setting it reads is
/// part of (it has nothing in place).
#[test]
fn the_switch_decides_and_a_front_node_runs_none() {
    assert_eq!(
        wanted(&[("enabled", "false"), ("port", "10000")]),
        Wanted::Off("media-server@enabled is false".to_string())
    );
    assert_eq!(
        wanted_with(&[("enabled", "true"), ("port", "10000")], true),
        Wanted::Off(moqui_core::edge::FRONT_ONLY.to_string())
    );
    let bind = on(&[("enabled", "true"), ("port", "10000")]);
    assert_eq!(bind.bind.to_string(), "127.0.0.1:10000");
    assert_eq!(bind.public, bind.bind);
    assert_eq!(bind.tcp_port, None);
    // the ICE-TCP port and the public address are each a new bind
    let tcp = on(&[("enabled", "true"), ("port", "10000"), ("tcp-port", "10001")]);
    assert_ne!(tcp, bind);
    let public = on(&[
        ("enabled", "true"),
        ("port", "10000"),
        ("public-address", "203.0.113.5"),
    ]);
    assert_ne!(public, bind);
    assert_eq!(public.public.to_string(), "203.0.113.5:10000");
}

/// On but unable to run is Failed, naming what is wrong (plans/Runtime-Config.md §3.2): a port that is not one, and
/// every address bound with no public address browsers reach.
#[test]
fn on_but_unable_to_run_is_failed_naming_it() {
    let Wanted::Failed(port) = wanted(&[("enabled", "true"), ("port", "media")]) else {
        panic!("a port that is not one");
    };
    assert!(port.contains("media-server@port"), "{port}");
    let Wanted::Failed(every) = wanted(&[("enabled", "true"), ("port", "10000"), ("host", "0.0.0.0")]) else {
        panic!("every address with no public address");
    };
    assert!(every.contains("media-server@public-address"), "{every}");
    assert!(matches!(
        wanted(&[
            ("enabled", "true"),
            ("port", "10000"),
            ("host", "0.0.0.0"),
            ("public-address", "203.0.113.5")
        ]),
        Wanted::On { .. }
    ));
}

/// The boot leaves it out only when its media port was busy; an ICE-TCP port busy alone leaves the media to start, and a
/// port the kernel picks is never busy.
#[test]
fn only_a_busy_media_port_skips_it_at_boot() {
    let bind = on(&[("enabled", "true"), ("port", "10000"), ("tcp-port", "10001")]);
    assert_eq!(
        skipped_at_boot(&bind, &[10000]).as_deref(),
        Some("port 10000 was busy at the start check")
    );
    assert_eq!(skipped_at_boot(&bind, &[10001]), None);
    let any = on(&[("enabled", "true"), ("port", "0")]);
    assert_eq!(skipped_at_boot(&any, &[0]), None);
}

/// Its engine is the process's one, so every change stops the old node before the new starts.
#[test]
fn every_change_stops_the_old_node_first() {
    let media = CallMedia::new();
    let old = on(&[("enabled", "true"), ("port", "10000")]);
    let new = on(&[("enabled", "true"), ("port", "10002")]);
    assert!(media.overlaps(&old, &new));
    assert!(media.overlaps(&old, &old));
    assert!(media.live());
    let target = media.target(&old).expect("its media port");
    assert_eq!((target.port, target.property), (10000, "media-server@port"));
}

/// The row names the media port, ICE-TCP and the advertised address, and an ICE-TCP port that did not open.
#[test]
fn its_row_names_its_ports_and_an_ice_tcp_port_that_did_not_open() {
    let bound = "127.0.0.1:10000".parse().unwrap();
    let public = "203.0.113.5:10000".parse().unwrap();
    assert_eq!(
        state_of(bound, public, Some("127.0.0.1:10001".parse().unwrap()), None),
        State::On("udp 127.0.0.1:10000, ICE-TCP tcp 127.0.0.1:10001, advertised as 203.0.113.5:10000".to_string())
    );
    let State::On(text) = state_of(
        bound,
        public,
        None,
        Some("media-server@tcp-port 10001 did not bind: busy"),
    ) else {
        panic!("on");
    };
    assert!(
        text.ends_with("; media-server@tcp-port 10001 did not bind: busy, which opens when call media starts again"),
        "{text}"
    );
}
