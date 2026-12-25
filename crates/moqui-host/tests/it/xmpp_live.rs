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

//! The XMPP server switched while the server runs (plans/archive/Runtime-Config.md RC8, docs/interfaces/XMPP.md): turned on,
//! moved and off, with the grace and at once; a client port busy at the start opened by the retry on the same node; a
//! setting applied in place; on an all-in-one node, a port the edge tunnels let go taken in the next pass (RC11-c).

#![cfg(all(unix, feature = "embedded-postgres", feature = "xmpp"))]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use moqui_core::listeners::{Action, Cause, Outcome, ReconcileRequest};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{connect, ClientRequestBuilder, Message, WebSocket};

/// One pass of the server's listener registry, as a person's change asks it, with `end_now`'s connections ended at
/// once, and the XMPP server's outcome.
fn xmpp_pass(factory: &moqui_core::context::ExecutionContextFactory, end_now: &[&str]) -> Outcome {
    let asked = Cause::Request {
        user: "xmpp-live".to_string(),
        reason: "the test".to_string(),
        selectors: Vec::new(),
    };
    xmpp_pass_for(factory, asked, end_now)
}

/// One pass of the server's listener registry for `cause`, and the XMPP server's outcome.
fn xmpp_pass_for(factory: &moqui_core::context::ExecutionContextFactory, cause: Cause, end_now: &[&str]) -> Outcome {
    let control = moqui_core::listeners::control(factory).expect("the server's listener control");
    let request = ReconcileRequest {
        cause,
        end_now: end_now.iter().map(ToString::to_string).collect(),
    };
    let outcomes = control.reconcile(request, Duration::from_secs(10)).unwrap();
    outcomes
        .into_iter()
        .find(|outcome| outcome.name == "XMPP")
        .expect("XMPP's outcome")
}

/// Set `settings` on the running server with the listeners' hook held, as the listener services do, so the pass that
/// applies them is the test's own ([`xmpp_pass`]).
fn xmpp_set(factory: &moqui_core::context::ExecutionContextFactory, settings: &[(&str, &str)]) {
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

/// Whether a connection to `port` on loopback is refused.
fn refused(port: u16) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(1)).is_err()
}

/// Wait up to `within` from `since` for `check` to hold.
fn soon(since: Instant, within: Duration, what: &str, check: &dyn Fn() -> bool) {
    while !check() {
        assert!(since.elapsed() < within, "{what} within {within:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A client stream before STARTTLS: what the server said is read as it comes.
struct Client(TcpStream);

impl Client {
    /// Whether the server keeps the stream open: nothing read within a short wait, and no end of the stream.
    fn still_open(&mut self) -> bool {
        let mut buf = [0_u8; 1024];
        match self.0.read(&mut buf) {
            Ok(0) => false,
            Ok(_) => true,
            Err(err) => matches!(
                err.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ),
        }
    }

    /// Open a stream to `moqui.local` on `port` and read the server's header and features, which offer STARTTLS.
    fn open(port: u16) -> Self {
        let mut stream = TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], port))).unwrap();
        stream.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        stream
            .write_all(
                b"<?xml version='1.0'?><stream:stream to='moqui.local' version='1.0' xmlns='jabber:client' \
                  xmlns:stream='http://etherx.jabber.org/streams'>",
            )
            .unwrap();
        let mut client = Self(stream);
        // the features element is written with its namespace declared, or with the header's prefix
        let said = client.read_for(&["</features>", "</stream:features>"], Duration::from_secs(5));
        assert!(said.contains("starttls"), "{said}");
        client
    }

    /// What the server sends until one of `ends` is in it, the stream closes, or `wait` is over.
    fn read_for(&mut self, ends: &[&str], wait: Duration) -> String {
        let deadline = Instant::now() + wait;
        let mut said = Vec::new();
        let mut buf = [0_u8; 4096];
        let done = |said: &[u8]| {
            let text = String::from_utf8_lossy(said);
            ends.iter().any(|end| text.contains(end))
        };
        while Instant::now() < deadline && !done(&said) {
            match self.0.read(&mut buf) {
                Ok(0) => break,
                Ok(count) => said.extend_from_slice(&buf[..count]),
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
        String::from_utf8_lossy(&said).into_owned()
    }
}

/// The status of a plain GET of `/xmpp-websocket`.
fn websocket_status(http: SocketAddr) -> u16 {
    status_of(http, "GET", "/xmpp-websocket")
}

/// The status of a `method` request of `path`.
fn status_of(http: SocketAddr, method: &str, path: &str) -> u16 {
    let request = crate::common::http_request(method, path, &[], "");
    crate::common::exchange(http, &request).0
}

/// XMPP's row in the startup report now.
fn xmpp_row(factory: &moqui_core::context::ExecutionContextFactory) -> moqui_core::startup::State {
    moqui_core::startup::report(factory)
        .entries()
        .into_iter()
        .find(|row| row.name == "XMPP")
        .expect("XMPP's row")
        .state
}

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

/// An XMPP WebSocket session (RFC 7395), its stream opened.
fn websocket(http: SocketAddr) -> Ws {
    let uri: tungstenite::http::Uri = format!("ws://{http}/xmpp-websocket").parse().unwrap();
    let (mut socket, response) = connect(ClientRequestBuilder::new(uri).with_sub_protocol("xmpp")).unwrap();
    assert_eq!(response.status().as_u16(), 101);
    if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
        stream.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    }
    socket
        .send(Message::Text(
            "<open xmlns='urn:ietf:params:xml:ns:xmpp-framing' to='moqui.local' version='1.0'/>".into(),
        ))
        .unwrap();
    let said = ws_read_for(&mut socket, "<open", Duration::from_secs(5));
    assert!(said.contains("<open"), "{said}");
    socket
}

/// What `socket` is sent until `end` is in it, it closes, or `wait` is over.
fn ws_read_for(socket: &mut Ws, end: &str, wait: Duration) -> String {
    let deadline = Instant::now() + wait;
    let mut said = String::new();
    while Instant::now() < deadline && !said.contains(end) {
        match socket.read() {
            Ok(Message::Text(text)) => said.push_str(&text),
            Ok(Message::Close(_)) => break,
            Ok(_) => {}
            Err(tungstenite::Error::Io(err))
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
    }
    said
}

/// A self-signed certificate for `moqui.local`, as PEM: the certificate and its key.
fn certificate() -> (String, String) {
    let issued = rcgen::generate_simple_self_signed(vec!["moqui.local".to_string()]).unwrap();
    let pem = |label: &str, der: &[u8]| {
        let body = STANDARD.encode(der);
        let lines: Vec<&str> = body
            .as_bytes()
            .chunks(64)
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect();
        format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
    };
    (
        pem("CERTIFICATE", issued.cert.der()),
        pem("PRIVATE KEY", &issued.signing_key.serialize_der()),
    )
}

/// XMPP switched while the server runs (plans/archive/Runtime-Config.md RC8): off at the start, its client port closed and
/// `/xmpp-websocket` not found; turned on with no domain it is Failed naming it, and once the domain is set it runs and
/// a client connects; moved to another port with "end connections now", the open session is told `system-shutdown` at
/// once and the old port refuses; turned off, the port refuses and the route answers 404 at once, and the open sessions,
/// TCP and WebSocket, go on through the grace and are then told `system-shutdown`.
#[test]
fn the_xmpp_server_turns_on_moves_and_off_while_the_server_runs() {
    if !crate::common::own_process() {
        return;
    }
    let (first, second) = (crate::common::free_port(), crate::common::free_port());
    let (cert, key) = certificate();
    let gate = crate::common::start_with_conf_files(
        "xmpp-live",
        None,
        &format!(r#"<xmpp-server port="{first}" host="127.0.0.1" tls-port="" websocket-enabled="true"/>"#),
        &[("moqui_conf__xmpp_server__enabled", "false")],
        &[("cert/default.crt", &cert), ("cert/default.key", &key)],
    );
    let factory = Arc::clone(gate.server.factory());
    let http = gate.server.address();
    assert_eq!(gate.server.xmpp_addresses(), (None, None), "off at the start");
    assert!(refused(first));
    assert_eq!(
        websocket_status(http),
        404,
        "the route is there, and answers 404 while off"
    );
    for method in ["GET", "OPTIONS"] {
        assert_eq!(
            status_of(http, method, "/xmpp-upload/token/a.txt"),
            404,
            "{method} of an upload while off"
        );
    }

    // on with no domain: Failed, naming it, and nothing listens
    xmpp_set(&factory, &[("xmpp-server@enabled", "true")]);
    let failed = xmpp_pass(&factory, &[]);
    assert_eq!(failed.action, Action::Failed);
    assert!(failed.detail.contains("no xmpp-server@domain"), "{}", failed.detail);
    assert!(refused(first));

    // the domain set, it runs: a client connects on its port
    xmpp_set(&factory, &[("xmpp-server@domain", "moqui.local")]);
    assert_eq!(xmpp_pass(&factory, &[]).action, Action::Started);
    assert_eq!(
        gate.server.xmpp_addresses().0.map(|address| address.port()),
        Some(first)
    );
    let mut open = Client::open(first);

    // moved, ending the old node's sessions now: the open session is told so at once, the old port refuses, the new
    // one answers
    xmpp_set(&factory, &[("xmpp-server@port", &second.to_string())]);
    assert_eq!(xmpp_pass(&factory, &["XMPP"]).action, Action::Rebound);
    let said = open.read_for(&["</stream:stream>"], Duration::from_secs(3));
    assert!(said.contains("system-shutdown"), "{said}");
    assert!(refused(first), "the old port is let go");
    assert_eq!(
        gate.server.xmpp_addresses().0.map(|address| address.port()),
        Some(second)
    );
    let ports = gate.server.tcp_ports();
    assert!(ports.contains(&second) && !ports.contains(&first), "{ports:?}");
    let mut tcp = Client::open(second);
    let mut ws = websocket(http);

    // off with the grace, set as System › Conf sets it (its hook asks for a pass, which drains in the background): the
    // port refuses and the route answers 404 at once, the open sessions go on, then are told system-shutdown
    let turned_off = Instant::now();
    factory
        .set_conf_value("xmpp-server@enabled", Some("false"), false)
        .unwrap();
    let grace = Duration::from_secs(4);
    soon(turned_off, grace, "the port refuses", &|| refused(second));
    soon(turned_off, grace, "no XMPP address", &|| {
        gate.server.xmpp_addresses() == (None, None)
    });
    soon(turned_off, grace, "the route answers 404", &|| {
        websocket_status(http) == 404
    });
    assert_eq!(
        tcp.read_for(&["system-shutdown"], Duration::from_millis(300)),
        "",
        "within the grace"
    );
    let said = tcp.read_for(&["</stream:stream>"], Duration::from_secs(8));
    assert!(said.contains("system-shutdown"), "{said}");
    assert!(turned_off.elapsed() >= grace, "{:?}", turned_off.elapsed());
    let said = ws_read_for(&mut ws, "system-shutdown", Duration::from_secs(3));
    assert!(said.contains("system-shutdown"), "{said}");
    assert_eq!(
        xmpp_row(&factory),
        moqui_core::startup::State::off("xmpp-server@enabled is false")
    );
}

/// A client port busy at the start leaves the other to open (plans/archive/Runtime-Config.md RC8): the server starts at boot,
/// its row names the busy port, and once the port is let go the retry opens it on the same node, so a session on the
/// other port stays open; a setting in place applies to that node with no new start; and turned off with "end
/// connections now", its TCP and WebSocket sessions are told `system-shutdown` at once.
#[test]
fn a_busy_client_port_is_opened_by_the_retry_and_settings_apply_in_place() {
    if !crate::common::own_process() {
        return;
    }
    let (starttls, direct) = (crate::common::free_port(), crate::common::free_port());
    let held = std::net::TcpListener::bind(("127.0.0.1", direct)).unwrap();
    let (cert, key) = certificate();
    let gate = crate::common::start_with_conf_files(
        "xmpp-refill",
        None,
        &format!(
            r#"<xmpp-server enabled="true" domain="moqui.local" port="{starttls}" host="127.0.0.1" tls-port="{direct}"
                websocket-enabled="true"/>"#
        ),
        &[],
        &[("cert/default.crt", &cert), ("cert/default.key", &key)],
    );
    let factory = Arc::clone(gate.server.factory());
    let http = gate.server.address();
    let at_boot = xmpp_row(&factory);
    assert!(
        matches!(&at_boot, moqui_core::startup::State::On(detail) if detail.contains("xmpp-server@tls-port did not open")),
        "{at_boot:?}"
    );
    assert_eq!(
        gate.server.xmpp_addresses(),
        (Some(SocketAddr::from(([127, 0, 0, 1], starttls))), None)
    );
    let mut open = Client::open(starttls);

    // the port let go, the retry opens it on the node that runs: the open session goes on
    drop(held);
    let refilled = xmpp_pass_for(&factory, Cause::Signal("retry"), &[]);
    assert_eq!(refilled.action, Action::Applied, "{}", refilled.detail);
    assert_eq!(
        gate.server.xmpp_addresses().1.map(|address| address.port()),
        Some(direct)
    );
    assert!(!refused(direct));
    assert!(open.still_open(), "a refill ends no session");
    let row = xmpp_row(&factory);
    assert!(
        matches!(&row, moqui_core::startup::State::On(detail) if !detail.contains("did not open")),
        "{row:?}"
    );

    // a setting in place: applied to the node that runs, its ports and sessions as they were
    xmpp_set(&factory, &[("xmpp-server@resume-seconds", "60")]);
    assert_eq!(xmpp_pass(&factory, &[]).action, Action::Applied);
    assert_eq!(
        gate.server.xmpp_addresses(),
        (
            Some(SocketAddr::from(([127, 0, 0, 1], starttls))),
            Some(SocketAddr::from(([127, 0, 0, 1], direct)))
        )
    );
    assert!(open.still_open(), "a setting in place ends no session");

    // off, ending its sessions now: the TCP and WebSocket ones are told so at once
    let mut ws = websocket(http);
    let turned_off = Instant::now();
    xmpp_set(&factory, &[("xmpp-server@enabled", "false")]);
    assert_eq!(xmpp_pass(&factory, &["XMPP"]).action, Action::Stopped);
    let said = open.read_for(&["</stream:stream>"], Duration::from_secs(3));
    assert!(said.contains("system-shutdown"), "{said}");
    let said = ws_read_for(&mut ws, "system-shutdown", Duration::from_secs(3));
    assert!(said.contains("system-shutdown"), "{said}");
    assert!(
        turned_off.elapsed() < Duration::from_secs(3),
        "at once, not after the grace: {:?}",
        turned_off.elapsed()
    );
    assert!(refused(starttls) && refused(direct));
}

/// On an all-in-one node a port XMPP newly wants is held by the edge tunnels until their entry, later in the same pass,
/// lets it go as the server's own XMPP port (plans/archive/Runtime-Config.md RC8-b, RC11-c): XMPP is named as missing it in that
/// pass, which then asks for one more at once, and XMPP opens it there on the node that runs, with no wait for the
/// 30-second retry.
#[cfg(feature = "edge")]
#[test]
fn an_all_in_one_nodes_xmpp_takes_a_port_the_tunnels_let_go_in_the_next_pass() {
    if !crate::common::own_process() {
        return;
    }
    let (starttls, tunnel) = (crate::common::free_port(), crate::common::free_port());
    let https = crate::common::free_port().to_string();
    let (cert, key) = certificate();
    let gate = crate::common::start_with_conf_files(
        "xmpp-allinone",
        None,
        &format!(
            r#"<xmpp-server enabled="true" domain="moqui.local" port="{starttls}" host="127.0.0.1" tls-port=""/>"#
        ),
        &[
            ("moqui_conf__instance__node_role", "all-in-one"),
            ("moqui_conf__webapp_list__webapp__WEBROOT__https_listen_port", &https),
            ("moqui_conf__webapp_list__webapp__WEBROOT__https_listen_enabled", "true"),
            ("moqui_conf__edge__xmpp_tls_port", &tunnel.to_string()),
            ("moqui_conf__edge__xmpp_host", "127.0.0.1"),
        ],
        &[("cert/default.crt", &cert), ("cert/default.key", &key)],
    );
    let factory = Arc::clone(gate.server.factory());
    let tunnels = || {
        moqui_core::startup::report(&factory)
            .entries()
            .into_iter()
            .find(|row| row.name == "Edge tunnels")
            .map(|row| row.state)
            .expect("the Edge tunnels row")
    };
    assert!(
        matches!(tunnels(), moqui_core::startup::State::On(detail) if detail.contains(&format!("127.0.0.1:{tunnel}"))),
        "the tunnels hold the port: {:?}",
        tunnels()
    );

    xmpp_set(&factory, &[("xmpp-server@tls-port", &tunnel.to_string())]);
    let asked = Instant::now();
    let moved = xmpp_pass(&factory, &["XMPP", "Edge tunnels"]);
    assert!(
        moved.detail.contains("xmpp-server@tls-port did not open"),
        "the tunnels held it in that pass: {moved:?}"
    );
    soon(asked, Duration::from_secs(5), "XMPP takes the port", &|| {
        gate.server.xmpp_addresses().1.map(|address| address.port()) == Some(tunnel)
    });
    assert!(!refused(tunnel));
    assert!(
        matches!(xmpp_row(&factory), moqui_core::startup::State::On(detail) if !detail.contains("did not open")),
        "{:?}",
        xmpp_row(&factory)
    );
    assert!(
        matches!(tunnels(), moqui_core::startup::State::Off(detail) if detail.contains("the server's own XMPP port")),
        "{:?}",
        tunnels()
    );
}
