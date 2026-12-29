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

//! Call media, TURN and the SIP engine switched while the server runs (plans/archive/Runtime-Config.md RC8): call media turned on
//! and moved, a call on it ended as its node goes; turned off with the grace, taking no new call and keeping the call
//! until the grace ends; a busy ICE-TCP port opened by the retry with the call kept (RC11-c); TURN on, moved to another
//! port with its allocation ended, and Failed once call media is off;
//! SIP Failed while call media is off and started in the same pass that turns call media on, call media's turn-off
//! refused while SIP depends on it unless confirmed, SIP off with the grace, and a busy SIP TCP port opened by the retry
//! on the same engine with its trunk's registration kept (RC11-d).

#![cfg(all(unix, feature = "embedded-postgres", feature = "rtc"))]

use std::collections::BTreeMap;
use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::listeners::{Action, Cause, Outcome, ReconcileRequest};
use moqui_core::startup::State;
use moqui_lib::object::{to_plain_string, Value};

/// One pass of the server's listener registry, as a person's change asks it, with `end_now`'s connections ended at
/// once: each listener's outcome.
pub(crate) fn pass(factory: &ExecutionContextFactory, end_now: &[&str]) -> Vec<Outcome> {
    let control = moqui_core::listeners::control(factory).expect("the server's listener control");
    let request = ReconcileRequest {
        cause: Cause::Request {
            user: "comms-live".to_string(),
            reason: "the test".to_string(),
            selectors: Vec::new(),
        },
        end_now: end_now.iter().map(ToString::to_string).collect(),
    };
    control.reconcile(request, Duration::from_secs(20)).unwrap()
}

/// `name`'s outcome among `outcomes`.
pub(crate) fn outcome<'a>(outcomes: &'a [Outcome], name: &str) -> &'a Outcome {
    outcomes
        .iter()
        .find(|outcome| outcome.name == name)
        .unwrap_or_else(|| panic!("{name}'s outcome in {outcomes:?}"))
}

/// Set `settings` on the running server with the listeners' hook held, as the listener services do, so the pass that
/// applies them is the test's own ([`pass`]).
pub(crate) fn set(factory: &ExecutionContextFactory, settings: &[(&str, &str)]) {
    let settings: Vec<(&str, Option<&str>)> = settings
        .iter()
        .map(|(selector, value)| (*selector, Some(*value)))
        .collect();
    moqui_core::context::conf_reload::set_many_holding(
        factory,
        &settings,
        false,
        moqui_core::context::conf_schema::Group::Listeners,
    )
    .unwrap();
}

/// `name`'s row in the startup report now.
fn row(factory: &ExecutionContextFactory, name: &str) -> State {
    moqui_core::startup::report(factory)
        .entries()
        .into_iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| panic!("{name}'s row"))
        .state
}

/// Wait up to `within` from `since` for `check` to hold.
fn soon(since: Instant, within: Duration, what: &str, check: &dyn Fn() -> bool) {
    while !check() {
        assert!(since.elapsed() < within, "{what} within {within:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether nothing holds UDP `port` on loopback.
fn udp_free(port: u16) -> bool {
    UdpSocket::bind(("127.0.0.1", port)).is_ok()
}

/// Run `name` as internal work in an entered context of `factory`: its answer and its errors.
fn service(
    factory: &Arc<ExecutionContextFactory>,
    name: &str,
    parameters: &[(&str, Value)],
) -> (BTreeMap<String, Value>, Vec<String>) {
    let context = factory.new_context();
    let _entered = context.enter();
    let parameters = parameters.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect();
    let _authz =
        moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::disable_authz);
    let out = moqui_core::service::sync(name, &parameters).unwrap_or_default();
    let errors = moqui_core::context::ExecutionContext::with_current(|ec| {
        let errors = ec.message().errors().to_vec();
        ec.message().clear_errors();
        errors
    })
    .unwrap_or_default();
    (out, errors)
}

/// This node's `CallMediaNode` row: whether it drains and its TURN URLs; none while it has none.
fn media_node(factory: &Arc<ExecutionContextFactory>) -> Option<(bool, String)> {
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz =
        moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::disable_authz);
    let rows = factory
        .entity()
        .unwrap()
        .find("moqui.call.CallMediaNode")
        .unwrap()
        .use_cache(false)
        .list()
        .unwrap();
    let node = rows.iter().next().map(|row| {
        let text = |name: &str| row.get(name).map(to_plain_string).unwrap_or_default();
        (text("draining") == "Y", text("turnUrls"))
    });
    node
}

/// A call from john.doe to a user made for it, answered, on this node's media: its id. Waits for the media node's row.
fn start_call(factory: &Arc<ExecutionContextFactory>, callee: &str) -> String {
    start_call_legs(factory, callee).0
}

/// [`start_call`], with john.doe's leg: the call's id and that leg's.
fn start_call_legs(factory: &Arc<ExecutionContextFactory>, callee: &str) -> (String, String) {
    let started = Instant::now();
    soon(started, Duration::from_secs(5), "the media node's row", &|| {
        media_node(factory).is_some_and(|(draining, _)| !draining)
    });
    let context = factory.new_context();
    let _entered = context.enter();
    let password = "Lagoon-quartz-77!";
    let created = crate::rtc::call(
        "org.moqui.impl.UserServices.create#UserAccount",
        &[
            ("username", Value::string(callee)),
            ("newPassword", Value::string(password)),
            ("newPasswordVerify", Value::string(password)),
            ("userFullName", Value::string("Comms Live")),
        ],
    );
    let callee_id = crate::rtc::text(&created, "userId");
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let started = crate::rtc::call(
        "org.moqui.call.CallServices.start#Call",
        &[("calleeUserIdList", Value::List(vec![Value::string(&callee_id)]))],
    );
    let call = crate::rtc::text(&started, "callSessionId");
    let caller_leg = crate::rtc::text(&started, "callLegId");
    moqui_core::user::internal_login_user(callee).unwrap();
    crate::rtc::call(
        "org.moqui.call.CallServices.answer#Call",
        &[("callSessionId", Value::string(&call))],
    );
    (call, caller_leg)
}

/// A call's status and end reason.
fn call_status(factory: &Arc<ExecutionContextFactory>, call: &str) -> (String, String) {
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz =
        moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::disable_authz);
    let row = factory
        .entity()
        .unwrap()
        .find("moqui.call.CallSession")
        .unwrap()
        .eq("callSessionId", Value::string(call))
        .use_cache(false)
        .one()
        .unwrap()
        .expect("the call's row");
    let text = |name: &str| row.get(name).map(to_plain_string).unwrap_or_default();
    (text("statusId"), text("endReasonEnumId"))
}

/// Call media switched while the server runs: off at the start, turned on it binds and registers its node, and a call
/// on it is answered; moved to another port with "end connections now", the old node stops before the new starts, the
/// old port is let go, and the call on it ends as a lost media node's (its participants told as at any end); the new
/// node takes the next call.
#[test]
fn call_media_turns_on_and_its_calls_end_when_it_moves() {
    if !crate::common::own_process() {
        return;
    }
    let (first, second) = (free_udp(), free_udp());
    let gate = crate::common::start_with_properties(
        "media-live",
        None,
        &[
            ("moqui_conf__media_server__enabled", "false"),
            ("moqui_conf__media_server__port", &first.to_string()),
        ],
    );
    let factory = Arc::clone(gate.server.factory());
    assert_eq!(gate.server.rtc_address(), None, "off at the start");
    assert_eq!(row(&factory, "Call media"), State::off("media-server@enabled is false"));

    set(&factory, &[("media-server@enabled", "true")]);
    let on = pass(&factory, &[]);
    assert_eq!(outcome(&on, "Call media").action, Action::Started, "{on:?}");
    assert_eq!(gate.server.rtc_address().map(|at| at.port()), Some(first));
    assert!(!udp_free(first));
    let call = start_call(&factory, "media.live.callee");
    assert_eq!(call_status(&factory, &call).0, "CssActive");

    set(&factory, &[("media-server@port", &second.to_string())]);
    let moved = pass(&factory, &["Call media"]);
    assert_eq!(outcome(&moved, "Call media").action, Action::Rebound, "{moved:?}");
    assert_eq!(gate.server.rtc_address().map(|at| at.port()), Some(second));
    assert!(udp_free(first), "the old media port is let go");
    assert_eq!(
        call_status(&factory, &call),
        ("CssEnded".to_string(), "CerMediaNodeLost".to_string()),
        "the call on the old node ended"
    );
    let next = start_call(&factory, "media.live.next");
    assert_eq!(call_status(&factory, &next).0, "CssActive", "the new node takes calls");
}

/// Call media turned off with the grace, as System › Conf sets it: it takes no new call at once (its node drains, and
/// SIP and TURN find no media), keeps the call on it through the grace, then lets its port go, removes its row and
/// ends the call.
#[test]
fn call_media_off_keeps_its_calls_through_the_grace() {
    if !crate::common::own_process() {
        return;
    }
    let port = free_udp();
    let gate = crate::common::start_with_properties(
        "media-grace",
        None,
        &[
            ("moqui_conf__media_server__enabled", "true"),
            ("moqui_conf__media_server__port", &port.to_string()),
        ],
    );
    let factory = Arc::clone(gate.server.factory());
    let call = start_call(&factory, "media.grace.callee");

    let turned_off = Instant::now();
    factory
        .set_conf_value("media-server@enabled", Some("false"), false)
        .unwrap();
    assert!(!udp_free(port), "its port is held as the turn-off returns");
    let grace = Duration::from_secs(3);
    soon(turned_off, grace, "no media address", &|| {
        gate.server.rtc_address().is_none()
    });
    soon(turned_off, grace, "the node drains", &|| {
        media_node(&factory).is_some_and(|(draining, _)| draining)
    });
    // the stop has begun: within its grace the call goes on, its port is held, and no new call is placed on it
    assert_eq!(call_status(&factory, &call).0, "CssActive", "within the grace");
    assert!(!udp_free(port), "its port is held through the grace");
    let (_, refused) = service(&factory, "org.moqui.call.CallServices.start#Call", &[]);
    assert!(!refused.is_empty(), "no new call while it drains");

    soon(turned_off, Duration::from_secs(12), "the call ended", &|| {
        call_status(&factory, &call).0 == "CssEnded"
    });
    assert!(
        turned_off.elapsed() >= Duration::from_secs(5),
        "{:?}",
        turned_off.elapsed()
    );
    assert!(udp_free(port), "its port is let go");
    assert_eq!(media_node(&factory), None, "its row is gone");
    assert_eq!(row(&factory, "Call media"), State::off("media-server@enabled is false"));
}

/// A UDP port nothing holds now.
fn free_udp() -> u16 {
    loop {
        let port = crate::common::free_port();
        if udp_free(port) {
            return port;
        }
    }
}

/// A TURN allocation from a loopback socket with `username`'s credential: the relayed address, or none within `wait`.
fn allocate(turn: SocketAddr, username: &str, password: &str, wait: Duration) -> Option<SocketAddr> {
    use turn_client_proto::api::{TurnClientApi, TurnEvent};
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.set_read_timeout(Some(Duration::from_millis(5))).unwrap();
    let local = socket.local_addr().unwrap();
    let mut config =
        turn_client_proto::api::TurnConfig::new(turn_client_proto::types::TurnCredentials::new(username, password));
    config.set_anonymous_username(turn_client_proto::stun::auth::Feature::Disabled);
    let mut client = turn_client_proto::udp::TurnClientUdp::allocate(local, turn, config);
    let start = Instant::now();
    let mut buf = [0_u8; 2048];
    while start.elapsed() < wait {
        let now = turn_client_proto::types::Instant::from_nanos(i64::try_from(start.elapsed().as_nanos()).unwrap());
        let _ = client.poll(now);
        while let Some(transmit) = client.poll_transmit(now) {
            let _ = socket.send_to(transmit.data.as_ref(), transmit.to);
        }
        while let Ok((count, from)) = socket.recv_from(&mut buf) {
            let transmit = turn_client_proto::api::Transmit {
                data: &buf[..count],
                transport: turn_client_proto::types::TransportType::Udp,
                from,
                to: local,
            };
            let _ = client.recv(transmit, now);
        }
        while let Some(event) = client.poll_event() {
            match event {
                TurnEvent::AllocationCreated(_, relayed) => return Some(relayed),
                TurnEvent::AllocationCreateFailed(_) => return None,
                _ => {}
            }
        }
    }
    None
}

/// TURN's secret in these tests.
const TURN_SECRET: &str = "comms-live-turn-secret";

/// TURN switched while the server runs, beside call media: off at the start, turned on it serves an allocation and the
/// media node registers its URL; moved to another port, the new server binds first and serves, and with "end
/// connections now" the old one lets its port and its allocation's relay go at once; with call media turned off it is
/// Failed naming it, and turned off it is off.
#[test]
fn turn_turns_on_moves_and_needs_call_media() {
    if !crate::common::own_process() {
        return;
    }
    let (first, second) = (free_udp(), free_udp());
    let gate = crate::common::start_with_properties(
        "turn-live",
        None,
        &[
            ("moqui_conf__media_server__enabled", "true"),
            ("moqui_conf__media_server__port", "0"),
            ("moqui_conf__media_server__turn_server__enabled", "false"),
            ("moqui_conf__media_server__turn_server__port", &first.to_string()),
            ("moqui_conf__media_server__turn_server__auth_secret", TURN_SECRET),
            ("moqui_conf__media_server__turn_server__relay_ports", "52000-52100"),
        ],
    );
    let factory = Arc::clone(gate.server.factory());
    assert_eq!(gate.server.turn_address(), None);
    assert_eq!(
        row(&factory, "TURN"),
        State::off("media-server/turn-server@enabled is false")
    );

    set(&factory, &[("media-server/turn-server@enabled", "true")]);
    assert_eq!(outcome(&pass(&factory, &[]), "TURN").action, Action::Started);
    let at = gate.server.turn_address().expect("TURN's UDP listener");
    assert_eq!(at.port(), first);
    let expiry = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 600;
    let (username, password) = moqui_rtc::turn::credential(TURN_SECRET.as_bytes(), "comms.live.leg", expiry);
    let relayed = allocate(at, &username, &password, Duration::from_secs(5)).expect("an allocation");
    let registered = Instant::now();
    soon(
        registered,
        Duration::from_secs(3),
        "the media node registers TURN's URL",
        &|| media_node(&factory).is_some_and(|(_, urls)| urls.contains(&format!(":{first}?transport=udp"))),
    );

    set(&factory, &[("media-server/turn-server@port", &second.to_string())]);
    assert_eq!(outcome(&pass(&factory, &["TURN"]), "TURN").action, Action::Rebound);
    let moved = gate.server.turn_address().expect("TURN's UDP listener");
    assert_eq!(moved.port(), second);
    assert!(udp_free(first), "the old port is let go");
    assert!(
        udp_free(relayed.port()),
        "the old server's allocation ended, its relay closed"
    );
    let (username, password) = moqui_rtc::turn::credential(TURN_SECRET.as_bytes(), "comms.live.next", expiry);
    assert!(allocate(moved, &username, &password, Duration::from_secs(5)).is_some());
    soon(
        Instant::now(),
        Duration::from_secs(3),
        "the media node registers the new URL",
        &|| media_node(&factory).is_some_and(|(_, urls)| urls.contains(&format!(":{second}?transport=udp"))),
    );

    set(&factory, &[("media-server@enabled", "false")]);
    let off = pass(&factory, &["Call media", "TURN"]);
    assert_eq!(outcome(&off, "Call media").action, Action::Stopped);
    let failed = outcome(&off, "TURN");
    assert_eq!(failed.action, Action::Stopped, "{failed:?}");
    assert!(
        matches!(row(&factory, "TURN"), State::Failed(why) if why.contains("call media is not running")),
        "{:?}",
        row(&factory, "TURN")
    );
    assert_eq!(gate.server.turn_address(), None);
    assert!(udp_free(second));

    set(&factory, &[("media-server/turn-server@enabled", "false")]);
    pass(&factory, &[]);
    assert_eq!(
        row(&factory, "TURN"),
        State::off("media-server/turn-server@enabled is false")
    );
}

/// A TURN listener busy at the start (its TCP port another socket holds) is named on the row while the UDP one serves
/// an allocation; once the port is let go, the 30-second retry opens it on the same server, and the allocation's relay
/// is still there.
#[test]
fn a_busy_turn_listener_is_opened_by_the_retry_on_the_same_server() {
    if !crate::common::own_process() {
        return;
    }
    let port = free_udp();
    let held = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let gate = crate::common::start_with_properties(
        "turn-refill",
        None,
        &[
            ("moqui_conf__media_server__enabled", "true"),
            ("moqui_conf__media_server__port", "0"),
            ("moqui_conf__media_server__turn_server__enabled", "true"),
            ("moqui_conf__media_server__turn_server__port", &port.to_string()),
            ("moqui_conf__media_server__turn_server__host", "127.0.0.1"),
            ("moqui_conf__media_server__turn_server__auth_secret", TURN_SECRET),
            ("moqui_conf__media_server__turn_server__relay_ports", "52200-52300"),
        ],
    );
    let factory = Arc::clone(gate.server.factory());
    let at = gate.server.turn_address().expect("the UDP listener opened");
    assert!(
        matches!(row(&factory, "TURN"), State::On(text) if text.contains("(TCP) did not bind")),
        "{:?}",
        row(&factory, "TURN")
    );
    let expiry = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 600;
    let (username, password) = moqui_rtc::turn::credential(TURN_SECRET.as_bytes(), "comms.refill.leg", expiry);
    let relayed = allocate(at, &username, &password, Duration::from_secs(5)).expect("an allocation over UDP");

    drop(held);
    let control = moqui_core::listeners::control(&factory).unwrap();
    let outcomes = control
        .reconcile(ReconcileRequest::new(Cause::Signal("retry")), Duration::from_secs(10))
        .unwrap();
    let refilled = outcome(&outcomes, "TURN");
    assert_eq!(refilled.action, Action::Applied, "{refilled:?}");
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", port)).is_ok(),
        "the TCP listener opened"
    );
    assert!(gate.server.tcp_ports().contains(&port), "the server names it");
    assert_eq!(gate.server.turn_address(), Some(at), "the same server");
    assert!(!udp_free(relayed.port()), "the allocation's relay is kept");
    assert!(
        matches!(row(&factory, "TURN"), State::On(text) if !text.contains("did not bind")),
        "{:?}",
        row(&factory, "TURN")
    );
}

/// Call media's ICE-TCP port held by another socket as it is turned on (plans/archive/Runtime-Config.md RC11-c): the UDP media
/// runs and takes a call, and the row names the port, which the listener keeps as its last error; once the port is let
/// go, the retry opens it on the same media node (the same media address), the call on it still active, and the row is
/// clean; a leg that joins then is offered ICE-TCP on that port, so the running driver was told.
#[test]
fn a_busy_ice_tcp_port_is_opened_by_the_retry_with_the_call_kept() {
    if !crate::common::own_process() {
        return;
    }
    let media = free_udp();
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let tcp = held.local_addr().unwrap().port();
    let gate = crate::common::start_with_properties(
        "media-tcp-refill",
        None,
        &[
            ("moqui_conf__media_server__enabled", "false"),
            ("moqui_conf__media_server__port", &media.to_string()),
            ("moqui_conf__media_server__tcp_port", &tcp.to_string()),
        ],
    );
    let factory = Arc::clone(gate.server.factory());
    let control = moqui_core::listeners::control(&factory).unwrap();
    let last_error = || {
        control
            .listeners()
            .into_iter()
            .find(|info| info.name == "Call media")
            .expect("call media's entry")
            .last_error
    };

    set(&factory, &[("media-server@enabled", "true")]);
    assert_eq!(outcome(&pass(&factory, &[]), "Call media").action, Action::Started);
    let at = gate.server.rtc_address().expect("the UDP media runs");
    let named = format!("media-server@tcp-port {tcp} did not bind");
    assert!(
        matches!(row(&factory, "Call media"), State::On(text) if text.contains(&named) && text.ends_with("which the retry opens")),
        "{:?}",
        row(&factory, "Call media")
    );
    assert!(
        last_error().is_some_and(|error| error.contains(&named)),
        "{:?}",
        last_error()
    );
    let (call, caller_leg) = start_call_legs(&factory, "media.tcp.callee");
    assert_eq!(call_status(&factory, &call).0, "CssActive");

    drop(held);
    let outcomes = control
        .reconcile(ReconcileRequest::new(Cause::Signal("retry")), Duration::from_secs(10))
        .unwrap();
    let refilled = outcome(&outcomes, "Call media");
    assert_eq!(refilled.action, Action::Applied, "{refilled:?}");
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", tcp)).is_ok(),
        "the ICE-TCP port opened"
    );
    assert_eq!(gate.server.rtc_address(), Some(at), "the same media node");
    assert_eq!(call_status(&factory, &call).0, "CssActive", "the call goes on");
    assert!(
        matches!(row(&factory, "Call media"), State::On(text) if text.contains(&format!("ICE-TCP tcp 127.0.0.1:{tcp}")) && !text.contains("did not bind")),
        "{:?}",
        row(&factory, "Call media")
    );
    assert_eq!(last_error(), None);

    let http = gate.server.address();
    let cookie = crate::common::sign_in(http, "john.doe", "moqui");
    factory.flush_sessions().unwrap();
    let mut peer = crate::rtc::Peer::new(crate::rtc::open_socket(http, &cookie), &call, &caller_leg);
    peer.join();
    let joined = crate::rtc::run_until(&mut [&mut peer], Duration::from_secs(5), |p| {
        p[0].frame("joined").is_some()
    });
    assert!(joined, "{:?}", peer.frames);
    let answer = peer
        .frame("joined")
        .and_then(|frame| frame["sdp"].as_str())
        .unwrap_or_default()
        .to_string();
    let offered = format!("127.0.0.1 {tcp} typ host");
    assert!(
        answer
            .lines()
            .any(|line| line.starts_with("a=candidate") && line.contains(&offered) && line.contains("tcptype passive")),
        "the answer offers ICE-TCP on {tcp}: {answer}"
    );
}

/// The SIP engine needs call media (plans/archive/Runtime-Config.md §3.2): on at the start with call media off it is Failed
/// naming it; the pass that turns call media on starts it too; call media turned off while it runs is refused naming it
/// unless confirmed, and confirmed, both go in one pass.
#[cfg(feature = "sip")]
#[test]
fn sip_follows_call_media_in_the_same_pass() {
    if !crate::common::own_process() {
        return;
    }
    let sip = free_udp();
    let gate = crate::common::start_with_properties(
        "sip-live",
        None,
        &[
            ("moqui_conf__media_server__enabled", "false"),
            ("moqui_conf__media_server__port", "0"),
            ("moqui_conf__sip_server__enabled", "true"),
            ("moqui_conf__sip_server__port", &sip.to_string()),
        ],
    );
    let factory = Arc::clone(gate.server.factory());
    assert!(
        matches!(row(&factory, "SIP"), State::Failed(why) if why.starts_with("call media is not running")),
        "{:?}",
        row(&factory, "SIP")
    );
    assert_eq!(gate.server.sip_address(), None);

    set(&factory, &[("media-server@enabled", "true")]);
    let on = pass(&factory, &[]);
    assert_eq!(outcome(&on, "Call media").action, Action::Started, "{on:?}");
    assert_eq!(outcome(&on, "SIP").action, Action::Started, "{on:?}");
    assert_eq!(gate.server.sip_address().map(|at| at.port()), Some(sip));
    let media = moqui_core::listeners::control(&factory)
        .unwrap()
        .listeners()
        .into_iter()
        .find(|row| row.name == "Call media")
        .unwrap();
    assert!(
        media.dependents.iter().any(|dependent| dependent.starts_with("SIP")),
        "{media:?}"
    );

    let operator = moqui_core::listeners::Actor::Operator { uid: 7 };
    let off = moqui_core::listeners::Change {
        reason: "the test".to_string(),
        end_now: true,
        ..moqui_core::listeners::Change::new("Call media", false)
    };
    let off = moqui_core::listeners::Change { persist: false, ..off };
    let refused = moqui_core::listeners::change(&factory, &off, &operator).unwrap_err();
    assert_eq!(
        refused.kind.confirmation(),
        Some("confirmDependents"),
        "{}",
        refused.message
    );
    assert!(refused.message.contains("SIP"), "{}", refused.message);
    let confirmed = moqui_core::listeners::Change {
        confirm_dependents: true,
        ..off
    };
    moqui_core::listeners::change(&factory, &confirmed, &operator).unwrap();
    assert!(
        matches!(row(&factory, "SIP"), State::Failed(why) if why.starts_with("call media is not running")),
        "{:?}",
        row(&factory, "SIP")
    );
    assert_eq!(gate.server.sip_address(), None);
    soon(Instant::now(), Duration::from_secs(5), "SIP's port let go", &|| {
        udp_free(sip)
    });
}

/// The SIP engine turned off with the grace: its address goes at once and it takes no new call, its listener holds its
/// port through the grace (its calls go on), then lets it go.
#[cfg(feature = "sip")]
#[test]
fn sip_off_keeps_its_port_through_the_grace() {
    if !crate::common::own_process() {
        return;
    }
    let sip = free_udp();
    let gate = crate::common::start_with_properties(
        "sip-grace",
        None,
        &[
            ("moqui_conf__media_server__enabled", "true"),
            ("moqui_conf__media_server__port", "0"),
            ("moqui_conf__sip_server__enabled", "true"),
            ("moqui_conf__sip_server__port", &sip.to_string()),
        ],
    );
    let factory = Arc::clone(gate.server.factory());
    assert_eq!(gate.server.sip_address().map(|at| at.port()), Some(sip));
    let turned_off = Instant::now();
    factory
        .set_conf_value("sip-server@enabled", Some("false"), false)
        .unwrap();
    soon(turned_off, Duration::from_secs(4), "no SIP address", &|| {
        gate.server.sip_address().is_none()
    });
    assert!(!udp_free(sip), "its port is held through the grace");
    soon(turned_off, Duration::from_secs(12), "its port let go", &|| {
        udp_free(sip)
    });
    assert!(
        turned_off.elapsed() >= Duration::from_secs(5),
        "{:?}",
        turned_off.elapsed()
    );
    assert_eq!(row(&factory, "SIP"), State::off("sip-server@enabled is false"));
    assert!(gate.server.rtc_address().is_some(), "call media goes on");
}

/// This node's `SipNode` row: whether it drains; none while it has none.
#[cfg(feature = "sip")]
fn sip_node_draining(factory: &Arc<ExecutionContextFactory>) -> Option<bool> {
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz =
        moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::disable_authz);
    let rows = factory
        .entity()
        .unwrap()
        .find("moqui.call.SipNode")
        .unwrap()
        .use_cache(false)
        .list()
        .unwrap();
    let draining = rows
        .iter()
        .next()
        .map(|row| row.get("draining").map(to_plain_string).unwrap_or_default() == "Y");
    draining
}

/// A trunk to `trunk` that registers, stored by john.doe once this node's SIP engine and call media are registered:
/// its id. The engine loads it and sends its REGISTER, which the test answers.
#[cfg(feature = "sip")]
fn store_registering_trunk(factory: &Arc<ExecutionContextFactory>, trunk: &crate::sip::Trunk) -> String {
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        let status = crate::rtc::call("org.moqui.call.VoiceServices.get#VoiceStatus", &[]);
        let up = |key: &str| matches!(status.get(key), Some(Value::List(list)) if !list.is_empty());
        if up("sipNodeList") && up("mediaNodeList") {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    crate::rtc::text(
        &crate::rtc::call(
            "org.moqui.call.VoiceServices.store#VoiceTrunk",
            &[
                ("name", Value::string("Fake trunk")),
                ("host", Value::string("127.0.0.1")),
                ("port", Value::I32(i32::from(trunk.addr().port()))),
                ("transportEnumId", Value::string("VtrUdp")),
                ("mediaEncryptionEnumId", Value::string("VmePlain")),
                ("providerProfileEnumId", Value::string("VppPlainLan")),
                ("username", Value::string("acct")),
                ("password", Value::string("pw-of-acct")),
                ("isRegister", Value::string("Y")),
            ],
        ),
        "voiceTrunkId",
    )
}

/// The SIP engine turned off with a call on it: through its grace it registers draining and refuses a new call from its
/// trunk with 503; then it hangs the call up (the trunk gets a BYE, and the call's phone leg is no longer answered), and,
/// turned off while the server runs, lets its trunk's registration go (a REGISTER with Expires 0).
#[cfg(feature = "sip")]
#[test]
fn sip_off_refuses_new_calls_then_hangs_up_and_lets_its_trunk_go() {
    use rsipstack::sip::prelude::HeadersExt;
    if !crate::common::own_process() {
        return;
    }
    const NUMBER: &str = "+15551230000";
    const OUTSIDE: &str = "+15557770000";
    let trunk = crate::sip::Trunk::new();
    let gate = crate::common::start_with_properties(
        "sip-hangup",
        None,
        &[
            ("moqui_conf__media_server__enabled", "true"),
            ("moqui_conf__media_server__port", "0"),
            ("moqui_conf__sip_server__enabled", "true"),
            ("moqui_conf__sip_server__port", "0"),
            ("moqui_conf__sip_server__rtp_ports", "42400-42499"),
        ],
    );
    let sip_at = gate.server.sip_address().expect("the SIP listener is up");
    let factory = Arc::clone(gate.server.factory());
    let trunk_id = store_registering_trunk(&factory, &trunk);
    {
        let context = factory.new_context();
        let _entered = context.enter();
        moqui_core::user::internal_login_user("john.doe").unwrap();
        let john = moqui_core::user::current_user_id().unwrap().expect("john is signed in");
        crate::rtc::call(
            "org.moqui.call.VoiceServices.store#PhoneNumber",
            &[
                ("phoneNumber", Value::string(NUMBER)),
                ("voiceTrunkId", Value::string(&trunk_id)),
                ("routeTypeEnumId", Value::string("PnrUser")),
                ("routeId", Value::string(&john)),
            ],
        );
        crate::rtc::call(
            "org.moqui.call.VoiceServices.grant#CallerId",
            &[("phoneNumber", Value::string(NUMBER)), ("userId", Value::string(&john))],
        );
        crate::rtc::call(
            "org.moqui.call.VoiceServices.store#VoiceUserSetting",
            &[
                ("userId", Value::string(&john)),
                ("outboundEnabled", Value::string("Y")),
            ],
        );
    }
    let (register, from) = trunk.request("REGISTER");
    let contact = crate::sip::values(&register.headers, "Contact")[0].clone();
    trunk.reply(&register, from, 200, &format!("Contact: {contact};expires=300\r\n"), "");

    // john calls a number: the trunk answers
    let placed = {
        let context = factory.new_context();
        let _entered = context.enter();
        moqui_core::user::internal_login_user("john.doe").unwrap();
        crate::rtc::call(
            "org.moqui.call.VoiceServices.place#PhoneCall",
            &[
                ("phoneNumber", Value::string(OUTSIDE)),
                ("fromNumber", Value::string(NUMBER)),
            ],
        )
    };
    let call_id = crate::rtc::text(&placed, "callSessionId");
    let (invite, from) = trunk.request("INVITE");
    let offer = moqui_sip::sdp::parse(&String::from_utf8_lossy(&invite.body)).unwrap();
    let (answer, _) = moqui_sip::sdp::answer(&offer, &trunk.local_media()).unwrap();
    trunk.reply(&invite, from, 200, "", &answer);
    trunk.request("ACK");

    // off with the grace: the pass waits for the stop, so it runs beside the trunk's side here
    set(&factory, &[("sip-server@enabled", "false")]);
    let turned_off = Instant::now();
    let stopping = {
        let factory = Arc::clone(&factory);
        std::thread::spawn(move || pass(&factory, &[]))
    };
    soon(
        turned_off,
        Duration::from_secs(3),
        "the engine registers draining",
        &|| sip_node_draining(&factory) == Some(true),
    );
    let offer = moqui_sip::sdp::offer(&trunk.local_media());
    let inbound = format!(
        "INVITE sip:{NUMBER}@{sip_at} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bK-grace1\r\nMax-Forwards: 70\r\n\
         From: <sip:{OUTSIDE}@127.0.0.1>;tag=grace1\r\nTo: <sip:{NUMBER}@{sip_at}>\r\nCall-ID: grace-call-1\r\n\
         CSeq: 1 INVITE\r\nContact: <sip:trunk@{}>\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{offer}",
        trunk.addr(),
        trunk.addr(),
        offer.len()
    );
    trunk.send(&inbound, sip_at);
    let refused = trunk.response(503);
    assert_eq!(refused.call_id_header().unwrap().value(), "grace-call-1");
    assert!(turned_off.elapsed() < Duration::from_secs(5), "within the grace");

    // after the grace: the call is hung up, then the trunk's registration let go
    let (bye, from) = trunk.request("BYE");
    trunk.reply(&bye, from, 200, "", "");
    assert!(
        turned_off.elapsed() >= Duration::from_secs(5),
        "{:?}",
        turned_off.elapsed()
    );
    let (unregister, from) = trunk.request("REGISTER");
    let expires = crate::sip::values(&unregister.headers, "Expires");
    let contacts = crate::sip::values(&unregister.headers, "Contact");
    assert!(
        expires.iter().any(|value| value.trim() == "0") || contacts.iter().any(|value| value.contains("expires=0")),
        "{expires:?} {contacts:?}"
    );
    trunk.reply(&unregister, from, 200, "", "");
    let outcomes = stopping.join().unwrap();
    assert_eq!(outcome(&outcomes, "SIP").action, Action::Stopped);
    assert_eq!(sip_node_draining(&factory), None, "its row is gone");
    // the voice services heard the phone leg end
    let phone_leg_open = || {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz =
            moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::disable_authz);
        let legs = factory
            .entity()
            .unwrap()
            .find("moqui.call.CallLeg")
            .unwrap()
            .eq("callSessionId", Value::string(&call_id))
            .eq("legTypeEnumId", Value::string("CltPstn"))
            .use_cache(false)
            .list()
            .unwrap();
        let open = legs.iter().any(|leg| {
            let status = leg.get("statusId").map(to_plain_string).unwrap_or_default();
            status == "ClsAnswered" || status == "ClsOffered"
        });
        open
    };
    soon(Instant::now(), Duration::from_secs(3), "the phone leg ended", &|| {
        !phone_leg_open()
    });
}

/// A loopback port whose TCP side the answer holds and whose UDP side is free.
#[cfg(feature = "sip")]
fn tcp_held_udp_free() -> (std::net::TcpListener, u16) {
    loop {
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = held.local_addr().unwrap().port();
        if udp_free(port) {
            return (held, port);
        }
    }
}

/// The SIP port's TCP side held by another socket as SIP is turned on (plans/archive/Runtime-Config.md RC11-d): the engine runs
/// on UDP and registers a trunk, and its row names the TCP port, which the listener keeps as its last error; once the
/// port is let go, the retry opens it on the same engine (the same SIP address), the trunk's registration kept (no
/// REGISTER again), the engine's `SipNode` row not draining, and the row clean.
#[cfg(feature = "sip")]
#[test]
fn a_busy_sip_tcp_port_is_opened_by_the_retry_on_the_same_engine() {
    if !crate::common::own_process() {
        return;
    }
    let (held, sip) = tcp_held_udp_free();
    let trunk = crate::sip::Trunk::new();
    let gate = crate::common::start_with_properties(
        "sip-tcp-refill",
        None,
        &[
            ("moqui_conf__media_server__enabled", "true"),
            ("moqui_conf__media_server__port", "0"),
            ("moqui_conf__sip_server__enabled", "false"),
            ("moqui_conf__sip_server__port", &sip.to_string()),
        ],
    );
    let factory = Arc::clone(gate.server.factory());
    let control = moqui_core::listeners::control(&factory).unwrap();
    let last_error = || {
        control
            .listeners()
            .into_iter()
            .find(|info| info.name == "SIP")
            .expect("SIP's entry")
            .last_error
    };

    set(&factory, &[("sip-server@enabled", "true")]);
    assert_eq!(outcome(&pass(&factory, &[]), "SIP").action, Action::Started);
    let at = gate.server.sip_address().expect("the UDP listener runs");
    assert_eq!(at.port(), sip);
    let named = format!("SIP TCP 127.0.0.1:{sip}");
    assert!(
        matches!(row(&factory, "SIP"), State::On(text) if text.contains(&named) && text.ends_with("which the retry opens")),
        "{:?}",
        row(&factory, "SIP")
    );
    assert!(
        last_error().is_some_and(|error| error.contains(&named)),
        "{:?}",
        last_error()
    );
    store_registering_trunk(&factory, &trunk);
    let (register, from) = trunk.request("REGISTER");
    let contact = crate::sip::values(&register.headers, "Contact")[0].clone();
    trunk.reply(&register, from, 200, &format!("Contact: {contact};expires=300\r\n"), "");

    drop(held);
    let outcomes = control
        .reconcile(ReconcileRequest::new(Cause::Signal("retry")), Duration::from_secs(10))
        .unwrap();
    let refilled = outcome(&outcomes, "SIP");
    assert_eq!(refilled.action, Action::Applied, "{refilled:?}");
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", sip)).is_ok(),
        "the TCP listener opened"
    );
    assert_eq!(gate.server.sip_address(), Some(at), "the same engine");
    assert_eq!(row(&factory, "SIP"), State::On(format!("udp {at}, tcp {at}")));
    assert_eq!(last_error(), None);
    assert_eq!(sip_node_draining(&factory), Some(false), "the engine never drained");
    // a short look only: the user agent's own test waits longer for a REGISTER that does not come
    let again = trunk.recv(Instant::now() + Duration::from_millis(300));
    assert!(
        !matches!(&again, Some((rsipstack::sip::SipMessage::Request(request), _)) if request.method.to_string() == "REGISTER"),
        "the trunk's registration is kept: {again:?}"
    );
}
