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

//! The services carried on the web listeners switched while the server runs (plans/archive/Runtime-Config.md §3.8, RC9): each
//! route is mounted always and reads its switch on each request; turned off it answers as a path the server does not
//! know (the screens' 404, its status and type), and its open sockets end at once; turned on it serves the next
//! request. Each change is set as System › Conf sets it (`set_conf_value`, which runs the `routes` hook, or the
//! `listeners` one for the OTLP receiver). `/agentws` with its default, `dev`, is not found on a server that is no dev
//! instance. The CI runner REST under `/ci/runner/` is switched the same way (RC11).

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum"))]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use tungstenite::stream::MaybeTlsStream;
use tungstenite::{connect, ClientRequestBuilder, Message, WebSocket};

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

const NOTWS: &str = "webapp-list/webapp[webroot]/endpoint[/notws]@enabled";
const DAV: &str = "dav-server@enabled";
const MCP: &str = "llm-facade/mcp@server-enabled";
const OTLP: &str = "telemetry/receiver@enabled";
const CI_RUNNER: &str = "git-ci@runner-enabled";

/// The status and content type of a `method` request of `path`.
fn answer(address: SocketAddr, method: &str, path: &str) -> (u16, Option<String>) {
    let (status, headers, _) = crate::common::exchange(address, &crate::common::http_request(method, path, &[], ""));
    (status, crate::common::header(&headers, "content-type"))
}

/// The status of an upgrade of `/notws` with `cookie`: 101 when it opens (the socket is then closed).
fn upgrade_status(address: SocketAddr, cookie: &str) -> u16 {
    match connect(request(address, cookie)) {
        Ok((socket, response)) => {
            drop(socket);
            response.status().as_u16()
        }
        Err(tungstenite::Error::Http(response)) => response.status().as_u16(),
        Err(err) => panic!("the upgrade failed: {err}"),
    }
}

fn request(address: SocketAddr, cookie: &str) -> ClientRequestBuilder {
    let uri: tungstenite::http::Uri = format!("ws://{address}/notws").parse().unwrap();
    ClientRequestBuilder::new(uri).with_header("Cookie", cookie)
}

/// Whether `socket` ends (a close frame, or the connection closed) within `within`, answering its pings meanwhile.
fn ends_within(socket: &mut Ws, within: Duration) -> bool {
    if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
        stream.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    }
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        match socket.read() {
            Ok(Message::Close(_)) => return true,
            Ok(_) => {}
            Err(tungstenite::Error::Io(err))
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return true,
        }
    }
    false
}

/// What the server sends back to `raw`, written as it is, until it closes the connection or sends nothing for a
/// second.
fn raw_exchange(address: SocketAddr, raw: &[u8]) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    stream.write_all(raw).unwrap();
    let mut said = Vec::new();
    let mut buf = [0_u8; 8192];
    loop {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(count) => said.extend_from_slice(&buf[..count]),
        }
    }
    String::from_utf8_lossy(&said).into_owned()
}

/// Set `selector` to `value` on the running server, not kept past the process, as System › Conf sets it: its group's
/// hook runs before this returns.
fn set(gate: &crate::common::Gate, selector: &str, value: &str) {
    gate.server
        .factory()
        .set_conf_value(selector, Some(value), false)
        .unwrap();
}

/// `/notws`, DAV, the MCP server and the OTLP receiver turned off and on while the server runs: off, each answers as an
/// unknown path does and the open notification socket ends at once; on again, each serves the next request.
#[test]
fn carried_services_turn_off_and_on_while_the_server_runs() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start_with_conf(
        "carried-live",
        r#"<llm-facade enabled="true"><mcp server-enabled="true"/></llm-facade>"#,
        &[],
    );
    let address = gate.server.address();
    let cookie = crate::common::sign_in(address, "john.doe", "moqui");
    gate.server.factory().flush_sessions().unwrap();
    // what a path the server does not know answers to each method: the screens' 404
    let unknown = |method: &str| answer(address, method, "/no-such-route-rc9");
    assert_eq!(unknown("GET").0, 404);

    // on: each serves
    let (mut socket, response) = connect(request(address, &cookie)).unwrap();
    assert_eq!(response.status().as_u16(), 101);
    assert_eq!(answer(address, "OPTIONS", "/dav/").0, 200, "DAV answers OPTIONS");
    assert_eq!(
        answer(address, "GET", "/.well-known/mcp.json").0,
        200,
        "the MCP server's card"
    );

    // off: the open socket ends at once, and each answers as the unknown path does
    let turned_off = Instant::now();
    set(&gate, NOTWS, "false");
    assert!(
        ends_within(&mut socket, Duration::from_secs(3)),
        "the open socket ends as its switch turns off"
    );
    assert!(turned_off.elapsed() < Duration::from_secs(3));
    assert_eq!(answer(address, "GET", "/notws"), unknown("GET"), "/notws off");
    assert_eq!(upgrade_status(address, &cookie), 404, "an upgrade of /notws off");
    set(&gate, DAV, "false");
    assert_eq!(
        answer(address, "OPTIONS", "/dav/"),
        unknown("OPTIONS"),
        "OPTIONS of /dav off"
    );
    assert_eq!(answer(address, "PROPFIND", "/dav/files"), unknown("PROPFIND"));
    assert_eq!(
        answer(address, "GET", "/.well-known/caldav"),
        answer(address, "GET", "/.well-known/no-such-rc9"),
        "no redirect while off"
    );
    set(&gate, MCP, "false");
    assert_eq!(
        answer(address, "GET", "/.well-known/mcp.json"),
        answer(address, "GET", "/.well-known/no-such-rc9"),
        "the MCP card off"
    );
    assert_eq!(answer(address, "POST", "/mcp"), unknown("POST"));
    // SEC-AI-88: an off route reads no body: one declared larger than max-body still gets the unknown path's 404, not
    // 413, answered with only a little of it sent
    let head = format!(
        "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{{\"jsonrpc\"",
        64 * 1024 * 1024
    );
    let unknown_post = format!("HTTP/1.1 {}", unknown("POST").0);
    let said = raw_exchange(address, head.as_bytes());
    assert!(said.starts_with(&unknown_post), "{said}");
    assert!(!said.starts_with("HTTP/1.1 413"), "{said}");
    // and a body that looks like another request is never read as one: one answer only
    let inner = "GET /no-such-route-smuggled HTTP/1.1\r\nHost: localhost\r\n\r\n";
    let smuggled = format!(
        "POST /mcp HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{inner}",
        inner.len()
    );
    let said = raw_exchange(address, smuggled.as_bytes());
    assert!(said.starts_with(&unknown_post), "{said}");
    assert_eq!(said.matches("HTTP/1.1 ").count(), 1, "{said}");

    // on again: each serves the next request
    set(&gate, NOTWS, "true");
    assert_eq!(upgrade_status(address, &cookie), 101, "/notws on again");
    set(&gate, DAV, "true");
    assert_eq!(answer(address, "OPTIONS", "/dav/").0, 200);
    set(&gate, MCP, "true");
    assert_eq!(answer(address, "GET", "/.well-known/mcp.json").0, 200);

    // the OTLP receiver's switch is the listeners' group too: off, a post answers as an unknown path; on, it asks for
    // an ingest key
    #[cfg(feature = "telemetry")]
    {
        let traces = || {
            let post = crate::common::http_request("POST", "/v1/traces", &[("Content-Type", "application/json")], "{}");
            crate::common::exchange(address, &post).0
        };
        assert_eq!(traces(), 401, "no ingest key");
        set(&gate, OTLP, "false");
        assert_eq!(traces(), unknown("POST").0);
        assert_eq!(answer(address, "POST", "/v1/traces"), unknown("POST"));
        set(&gate, OTLP, "true");
        assert_eq!(traces(), 401);
    }
    #[cfg(not(feature = "telemetry"))]
    let _ = OTLP;

    // the CI runner REST: on, it answers a runner's call with no token itself (no job's, runner's or pool's: not the
    // unknown path's 404); off, it is the unknown path; on again, the runner's answer again
    #[cfg(feature = "git")]
    {
        let claim = || answer(address, "POST", "/ci/runner/claim");
        let served = claim();
        assert_ne!(served.0, 404, "{served:?}");
        set(&gate, CI_RUNNER, "false");
        assert_eq!(claim(), unknown("POST"), "/ci/runner/ off");
        assert_eq!(answer(address, "GET", "/ci/runner/jobs/1/job"), unknown("GET"));
        set(&gate, CI_RUNNER, "true");
        assert_eq!(claim(), served);
    }
    #[cfg(not(feature = "git"))]
    let _ = CI_RUNNER;

    // Agent Code's switch is dev by default, and the tests' servers are no dev instance: its socket and descriptor are
    // not found
    #[cfg(feature = "code")]
    {
        assert!(!moqui_core::devtools::is_dev_instance());
        assert_eq!(
            answer(address, "GET", "/.well-known/moqui/agent-code"),
            answer(address, "GET", "/.well-known/no-such-rc9")
        );
        assert_eq!(answer(address, "GET", "/agentws"), unknown("GET"));
    }
}
