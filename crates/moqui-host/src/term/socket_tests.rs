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

use super::{admitted, is_terminal_path, peer};
use crate::term::access::Facts;

fn request(path: &str, headers: &[(&str, &str)]) -> http::Request<()> {
    let mut builder = http::Request::builder().method("POST").uri(path);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    builder.body(()).unwrap()
}

const SIGNED: [(&str, &str); 2] = [("x-moqui-terminal-session", "s1"), ("x-moqui-terminal-token", "t1")];

/// The socket is the terminal's alone: no other route, and none by a path that another reader takes for another.
#[test]
fn only_the_terminals_paths_are_served() {
    for path in [
        "/rest/s1/moqui/terminal",
        "/rest/s1/moqui/terminal/a1B2-c_3/screen",
        "/rest/s1/moqui/terminal/a1/wait",
    ] {
        assert!(is_terminal_path(path), "{path}");
    }
    for path in [
        "/",
        "/rest/s1/moqui",
        "/rest/s1/moqui/terminals",
        "/rest/s1/moqui/terminal/",
        "/rest/s1/moqui/terminal//screen",
        "/rest/s1/moqui/terminal/../users",
        "/rest/s1/moqui/terminal/%2e%2e/users",
        "/rest/s1/moqui/terminal/a;b/screen",
        "//rest/s1/moqui/terminal",
        "/qapps",
        "/termws",
    ] {
        assert!(!is_terminal_path(path), "{path}");
        assert!(admitted(request(path, &SIGNED)).is_none(), "{path}");
    }
}

/// Without a session's id and token nothing goes on, and with them no other credential and nothing that says where the
/// request came from does.
#[test]
fn a_request_goes_on_with_its_token_and_no_other_credential() {
    let path = "/rest/s1/moqui/terminal/s1/screen?scope=last";
    assert!(admitted(request(path, &[])).is_none());
    assert!(admitted(request(path, &SIGNED[..1])).is_none());
    assert!(admitted(request(path, &SIGNED[1..])).is_none());
    assert!(admitted(request(path, &[SIGNED[0], ("x-moqui-terminal-token", "")])).is_none());

    let mut headers = SIGNED.to_vec();
    headers.extend([
        ("accept", "application/json"),
        ("host", "elsewhere.example.com"),
        ("cookie", "JSESSIONID=1"),
        ("authorization", "Basic x"),
        ("login_key", "k"),
        ("api_key", "k"),
        ("x-forwarded-for", "192.0.2.1"),
        ("origin", "https://localhost"),
        ("x-moqui-terminal-ticket", "ticket"),
    ]);
    // a request line with a host of its own, which would stand for the Host header
    let on = admitted(request(&format!("http://elsewhere.example.com{path}"), &headers)).unwrap();
    assert_eq!(on.uri().to_string(), path);
    let mut names: Vec<&str> = on.headers().keys().map(http::HeaderName::as_str).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["accept", "host", "x-moqui-terminal-session", "x-moqui-terminal-token"]
    );
    assert_eq!(on.headers()["host"], "localhost");
}

/// What the socket's peer may do is what a loopback connection may: a token is taken from it, and it is not the Desktop
/// app's own page, which opens a shell with no recent sign-in.
#[test]
fn its_peer_is_a_loopback_connection_and_not_in_process() {
    let peer = peer();
    let facts = Facts::of(
        Some(peer.remote.ip()),
        peer.via,
        peer.https,
        "",
        peer.client.to_string(),
        |_| None,
    );
    assert!(facts.loopback_direct());
    assert!(!matches!(facts.place(), crate::term::access::Place::Local));
}
