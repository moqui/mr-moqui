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
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::listeners::Cause;
use moqui_core::startup::State;
use moqui_lib::sync::lock;

use super::{media_wanted, skipped_at_boot, state_of, CallMedia};
use crate::listeners::{BootInputs, Ctx, Draining, Listener, Running, StopHow, Wanted};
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

/// On but unable to run is Failed, naming what is wrong (plans/archive/Runtime-Config.md §3.2): a port that is not one, and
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
        text.ends_with("; media-server@tcp-port 10001 did not bind: busy, which the retry opens"),
        "{text}"
    );
}

/// The context of a pass by a person, for a start called alone.
fn pass_ctx<'a>(
    factory: &'a Arc<ExecutionContextFactory>,
    draining: &'a Arc<Draining>,
    boot: &'a BootInputs,
    cause: &'a Cause,
) -> Ctx<'a> {
    Ctx {
        factory,
        conf: factory.conf_snapshot(),
        draining,
        boot,
        web: None,
        cause,
    }
}

/// An ICE-TCP port another socket holds (plans/archive/Runtime-Config.md RC11-c): the start runs the UDP media, names the port
/// on its row and in `incomplete`, which the registry keeps as its last error; once the port is free, a start for the
/// same settings takes the running node over (the same media socket) and opens it, and the old run's stop then stops
/// nothing, with nothing to end now. A start of other settings while it runs is refused, never a second engine; the
/// last run's stop lets the ports go.
#[test]
fn a_start_for_the_same_settings_takes_the_node_over_to_open_its_ice_tcp_port() {
    // the process's driver channel: one test at a time sets it
    let _one = lock(&crate::rtc::CHANNEL_TESTS);
    let context = ExecutionContextFactory::test_context();
    let factory = Arc::clone(context.factory());
    let (draining, cause) = (Arc::default(), Cause::Signal("retry"));
    let boot = BootInputs {
        bind: crate::ListenBind::None,
        runtime_dir: PathBuf::from("runtime-of-the-test"),
        cluster_posts: Arc::default(),
    };
    let ctx = pass_ctx(&factory, &draining, &boot, &cause);
    let held = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = held.local_addr().unwrap().port();
    let bind = on(&[("enabled", "true"), ("port", "0"), ("tcp-port", &port.to_string())]);
    let media = CallMedia::new();

    let mut first = media.start(&ctx, &bind, &()).unwrap().expect("a run");
    let missing = first.incomplete().expect("the ICE-TCP port is named");
    assert!(
        missing.starts_with(&format!("media-server@tcp-port {port} did not bind")),
        "{missing}"
    );
    let State::On(text) = first.state() else { panic!("on") };
    assert!(text.ends_with(", which the retry opens"), "{text}");
    let at = first.address().expect("the media socket");
    assert_eq!(crate::rtc::address(&factory), Some(at));

    drop(held);
    let mut second = media.start(&ctx, &bind, &()).unwrap().expect("a run");
    assert!(
        first.node.fresh && !second.node.fresh,
        "the second took the first's node over"
    );
    assert_eq!(second.incomplete(), None);
    assert_eq!(second.address(), Some(at), "the same node");
    assert!(
        matches!(second.state(), State::On(text) if text.contains(&format!("ICE-TCP tcp 127.0.0.1:{port}"))),
        "{:?}",
        second.state()
    );
    first.begin_stop(StopHow::Grace(Duration::from_secs(5)));
    assert!(first.end_now().is_none(), "the old run stopped nothing");
    assert!(first.finished(Duration::ZERO));
    drop(first);
    assert_eq!(
        crate::rtc::address(&factory),
        Some(at),
        "the node goes on with the new run"
    );
    assert!(TcpStream::connect(("127.0.0.1", port)).is_ok(), "ICE-TCP accepts");

    let other = on(&[("enabled", "true"), ("port", "0")]);
    let refused = media
        .start(&ctx, &other, &())
        .err()
        .expect("other settings while it runs");
    assert!(refused.to_string().contains("other settings"), "{refused}");

    second.begin_stop(StopHow::Now);
    assert!(second.end_now().is_some());
    assert!(
        second.finished(Duration::from_secs(10)),
        "the last run's stop stops the node"
    );
    assert_eq!(second.node.tcp(), None, "ICE-TCP is closed with it");
    drop(second);
    assert_eq!(crate::rtc::address(&factory), None);
    assert!(
        TcpListener::bind(("127.0.0.1", port)).is_ok(),
        "the ICE-TCP port is let go"
    );
}
