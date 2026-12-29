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
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::listeners::Cause;
use moqui_core::startup::State;

use super::{sip_wanted, skipped_at_boot, state_of, Sip, MEDIA_OFF};
use crate::listeners::{BootInputs, Ctx, Draining, Listener, Running, StopHow, Wanted};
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

/// Off while the switch is off; on with call media off it is Failed naming it (plans/archive/Runtime-Config.md §3.2), and on with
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

/// The row names each listener, and one that did not open, which the retry opens (plans/archive/Runtime-Config.md RC11-d).
#[test]
fn its_row_names_its_listeners_and_one_that_did_not_open() {
    let bound = moqui_sip::ua::Bound {
        udp: Some("127.0.0.1:5060".parse().unwrap()),
        tcp: Some("127.0.0.1:5060".parse().unwrap()),
        tls: None,
    };
    assert_eq!(
        state_of(
            &bound,
            &["sip-server@tls-port 5061 did not open: no certificate".to_string()]
        ),
        State::On(
            "udp 127.0.0.1:5060, tcp 127.0.0.1:5060; sip-server@tls-port 5061 did not open: no certificate, which the \
             retry opens"
                .to_string()
        )
    );
}

/// A listener that did not open is logged once for each reason while the engine is taken over by the retry, and again
/// for an engine started anew (plans/archive/Runtime-Config.md RC11-d).
#[test]
fn a_reason_is_logged_once_until_it_changes_or_the_engine_is_new() {
    let sip = Sip::new();
    let (tls, tcp) = ("no certificate".to_string(), "TCP busy".to_string());
    assert_eq!(
        sip.newly_failing(&[tls.clone(), tcp.clone()], true),
        ["no certificate", "TCP busy"]
    );
    assert!(
        sip.newly_failing(&[tls.clone(), tcp.clone()], false).is_empty(),
        "the same at the retry"
    );
    assert!(
        sip.newly_failing(std::slice::from_ref(&tls), false).is_empty(),
        "TCP opened"
    );
    assert_eq!(
        sip.newly_failing(&[tls.clone(), tcp.clone()], false),
        ["TCP busy"],
        "busy again"
    );
    assert_eq!(
        sip.newly_failing(&[tls.clone(), tcp], true),
        ["no certificate", "TCP busy"],
        "a new engine"
    );
    assert!(sip.newly_failing(&[], false).is_empty());
    assert_eq!(
        sip.newly_failing(&[tls], false),
        ["no certificate"],
        "forgotten once it opened"
    );
}

/// The context of a pass by the retry, for a start called alone.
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

/// A loopback port whose TCP side the answer holds and whose UDP side is free.
fn tcp_held_udp_free() -> (TcpListener, u16) {
    loop {
        let held = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = held.local_addr().unwrap().port();
        if UdpSocket::bind(("127.0.0.1", port)).is_ok() {
            return (held, port);
        }
    }
}

/// On, on `port` (UDP and TCP).
fn on_port(port: u16) -> SipSettings {
    let port = port.to_string();
    match wanted(&[("enabled", "true"), ("port", &port)], true) {
        Wanted::On { bind, .. } => bind,
        other => panic!("{port}: {other:?}"),
    }
}

/// A TCP port another socket holds (plans/archive/Runtime-Config.md RC11-d): the start runs the engine on UDP, names the port on
/// its row and in `incomplete`, which the registry keeps as its last error; once the port is free, a start for the same
/// settings takes the running engine over (the same address) and opens it, and the old run's stop then stops nothing,
/// with nothing to end now. A start of other settings while it runs is refused, never a second engine; the last run's
/// stop lets the ports go.
#[test]
fn a_start_for_the_same_settings_takes_the_engine_over_to_open_a_listener() {
    let context = ExecutionContextFactory::test_context();
    let factory = Arc::clone(context.factory());
    let (draining, cause) = (Arc::default(), Cause::Signal("retry"));
    let boot = BootInputs {
        bind: crate::ListenBind::None,
        runtime_dir: PathBuf::from("runtime-of-the-test"),
        cluster_posts: Arc::default(),
    };
    let ctx = pass_ctx(&factory, &draining, &boot, &cause);
    let (held, port) = tcp_held_udp_free();
    let at = SocketAddr::from(([127, 0, 0, 1], port));
    let settings = on_port(port);
    let sip = Sip::new();

    let mut first = sip.start(&ctx, &settings, &()).unwrap().expect("a run");
    let missing = first.incomplete().expect("the TCP listener is named");
    assert!(missing.contains(&format!("SIP TCP {at}")), "{missing}");
    let State::On(text) = first.state() else { panic!("on") };
    assert!(text.starts_with(&format!("udp {at}; ")), "{text}");
    assert!(text.ends_with(", which the retry opens"), "{text}");
    assert_eq!(first.address(), Some(at));
    assert!(first.tcp_addresses().is_empty(), "its TCP listener is not open");
    assert_eq!(crate::sip::address(&factory), Some(at));

    drop(held);
    let mut second = sip.start(&ctx, &settings, &()).unwrap().expect("a run");
    assert!(
        first.node.fresh && !second.node.fresh,
        "the second took the first's engine over"
    );
    assert_eq!(second.incomplete(), None);
    assert_eq!(second.address(), Some(at), "the same engine");
    assert_eq!(second.tcp_addresses(), [at]);
    assert_eq!(second.state(), State::On(format!("udp {at}, tcp {at}")));
    first.begin_stop(StopHow::Grace(Duration::from_secs(5)));
    assert!(first.end_now().is_none(), "the old run stopped nothing");
    assert!(first.finished(Duration::ZERO));
    drop(first);
    assert!(crate::sip::running(&factory), "the engine goes on with the new run");
    assert_eq!(crate::sip::address(&factory), Some(at));
    assert!(TcpStream::connect(at).is_ok(), "the TCP listener accepts");

    let (_other_held, other_port) = tcp_held_udp_free();
    let refused = sip
        .start(&ctx, &on_port(other_port), &())
        .err()
        .expect("other settings while it runs");
    assert!(refused.to_string().contains("other settings"), "{refused}");

    second.begin_stop(StopHow::Now);
    assert!(second.end_now().is_some());
    assert!(
        second.finished(Duration::from_secs(10)),
        "the last run's stop stops the engine"
    );
    drop(second);
    assert!(!crate::sip::running(&factory));
    assert!(UdpSocket::bind(at).is_ok(), "the UDP port is let go");
    assert!(TcpListener::bind(at).is_ok(), "the TCP port is let go");
}
