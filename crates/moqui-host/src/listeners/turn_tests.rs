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

use moqui_core::startup::State;

use super::{skipped_at_boot, state_of, turn_overlaps, turn_wanted, MEDIA_OFF};
use crate::listeners::Wanted;
use crate::rtc::turn::{Bound, TurnBind, TurnLive};

/// Call media bound and advertised.
fn media() -> Option<(SocketAddr, SocketAddr)> {
    Some(("127.0.0.1:10000".parse().unwrap(), "203.0.113.5:10000".parse().unwrap()))
}

/// What TURN wants of the conf `given` (selectors in `media-server/turn-server`), with call media at `media`, not on a
/// front node.
fn wanted(given: &[(&str, &str)], media: Option<(SocketAddr, SocketAddr)>) -> Wanted<TurnBind, TurnLive> {
    let conf: HashMap<String, String> = given
        .iter()
        .map(|(name, value)| (format!("media-server/turn-server@{name}"), (*value).to_string()))
        .collect();
    turn_wanted(
        &|selector: &str| conf.get(selector).cloned().unwrap_or_default(),
        media,
        false,
    )
}

/// On, on the written port, with a secret.
const ON: [(&str, &str); 3] = [("enabled", "true"), ("port", "3478"), ("auth-secret", "s3cret")];

fn on_with(more: &[(&'static str, &'static str)]) -> (TurnBind, TurnLive) {
    let given: Vec<(&str, &str)> = ON.iter().chain(more).copied().collect();
    match wanted(&given, media()) {
        Wanted::On { bind, in_place } => (bind, in_place),
        other => panic!("{more:?}: {other:?}"),
    }
}

/// Off while the switch is off; on with call media not running it is Failed naming that (plans/archive/Runtime-Config.md §3.2),
/// since it relays to call media and only call media advertises it; on with call media, its server.
#[test]
fn the_switch_decides_and_it_needs_call_media() {
    assert_eq!(
        wanted(&[("enabled", "false"), ("port", "3478")], media()),
        Wanted::Off("media-server/turn-server@enabled is false".to_string())
    );
    assert_eq!(wanted(&ON, None), Wanted::Failed(MEDIA_OFF.to_string()));
    let (bind, live) = on_with(&[]);
    assert_eq!(
        (bind.bind.to_string(), bind.port),
        ("127.0.0.1".to_string(), Some(3478))
    );
    assert_eq!(bind.public_host, "203.0.113.5");
    assert_eq!(
        live.allowed_peers,
        vec![
            "203.0.113.5:10000".parse::<SocketAddr>().unwrap(),
            "127.0.0.1:10000".parse().unwrap()
        ]
    );
    // a front node runs none
    let front = turn_wanted(&|_: &str| "true".to_string(), media(), true);
    assert_eq!(front, Wanted::Off(moqui_core::edge::FRONT_ONLY.to_string()));
}

/// Call media moved to another port changes only what TURN takes in place (its relay peer), so the server and its
/// allocations go on; the secret starts a new one.
#[test]
fn call_media_moved_applies_in_place_and_a_secret_binds_again() {
    let (bind, live) = on_with(&[]);
    let moved = Some(("127.0.0.1:10002".parse().unwrap(), "203.0.113.5:10002".parse().unwrap()));
    let Wanted::On {
        bind: moved_bind,
        in_place: moved_live,
    } = wanted(&ON, moved)
    else {
        panic!("on");
    };
    assert_eq!(moved_bind, bind);
    assert_ne!(moved_live, live);
    let (secret, _) = on_with(&[("auth-secret", "another")]);
    assert_ne!(secret, bind);
}

/// On but unable to start is Failed naming it: no secret, no port that is one; a port that is not one beside one that
/// is is named in place and left closed.
#[test]
fn on_but_unable_to_start_is_failed_naming_it() {
    let Wanted::Failed(secret) = wanted(&[("enabled", "true"), ("port", "3478")], media()) else {
        panic!("no secret");
    };
    assert!(secret.contains("auth-secret"), "{secret}");
    let Wanted::Failed(none) = wanted(&[("enabled", "true"), ("port", "x"), ("auth-secret", "s")], media()) else {
        panic!("no port that is one");
    };
    assert!(none.contains("media-server/turn-server@port x"), "{none}");
    let (bind, live) = on_with(&[("tls-port", "five")]);
    assert_eq!((bind.port, bind.tls_port), (Some(3478), None));
    assert!(live.problems[0].contains("tls-port five"), "{:?}", live.problems);
}

/// A server for new ports binds before the old stops unless a port collides; the boot leaves it out only when every
/// listener was busy (the one port's UDP and TCP both).
#[test]
fn new_ports_bind_first_and_the_boot_skips_only_all_busy() {
    let (old, _) = on_with(&[]);
    let (moved, _) = on_with(&[("port", "3479")]);
    let (tls, _) = on_with(&[("tls-port", "5349")]);
    assert!(!turn_overlaps(&old, &moved), "a new port binds first");
    assert!(turn_overlaps(&old, &tls), "the same port stops the old first");
    let (any, _) = on_with(&[("port", "0")]);
    assert!(!turn_overlaps(&any, &any), "a port the kernel picks never collides");
    assert_eq!(skipped_at_boot(&old, &[3478]), None, "the UDP or TCP one alone");
    assert_eq!(
        skipped_at_boot(&old, &[3478, 3478]).as_deref(),
        Some("port 3478 was busy at the start check")
    );
    assert_eq!(skipped_at_boot(&tls, &[3478, 3478]), None, "its TLS port was free");
    assert_eq!(
        skipped_at_boot(&tls, &[5349, 3478, 3478]).as_deref(),
        Some("ports 3478 and 5349 were busy at the start check")
    );
}

/// The row names its URLs, then what is not as it should be and what did not open.
#[test]
fn its_row_names_its_urls_and_what_did_not_open() {
    let (bind, live) = on_with(&[("tls-port", "five")]);
    let bound = Bound {
        udp: Some("127.0.0.1:3478".parse().unwrap()),
        ..Bound::default()
    };
    let State::On(text) = state_of(
        &bind,
        &bound,
        &live,
        &["media-server/turn-server@port 3478 (TCP) did not bind".to_string()],
    ) else {
        panic!("on");
    };
    assert!(text.starts_with("turn:203.0.113.5:3478?transport=udp; "), "{text}");
    assert!(
        text.contains("tls-port five") && text.ends_with("(TCP) did not bind"),
        "{text}"
    );
}

/// A public host that is a name is read as written at each pass, never looked up there (plans/archive/Runtime-Config.md RC8):
/// two passes give the same bind whatever it resolves to between them, so a lookup that answers another address, or
/// none, starts no new server and holds no pass on the resolver.
#[test]
fn a_public_host_name_gives_the_same_bind_at_each_pass() {
    let (first, first_live) = on_with(&[("public-host", "turn.example.invalid")]);
    let (second, second_live) = on_with(&[("public-host", "turn.example.invalid")]);
    assert_eq!(first, second);
    assert_eq!(first_live, second_live);
    assert_eq!(first.public_host, "turn.example.invalid");
}
