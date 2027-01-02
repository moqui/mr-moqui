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

//! The browser terminal: the shell offers it in the account menu, its screen is the xterm.js component, and its socket,
//! `/termws`, is refused without a session, runs the apps as the signed in user once the page sends its size, gives
//! `terminal` `max-sessions-per-user` as the close reason of a second socket, and ends on Ctrl+Q with the terminal put back.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "tui"))]

use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use tungstenite::stream::MaybeTlsStream;
use tungstenite::{connect, ClientRequestBuilder, Message, WebSocket};

pub(crate) type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

fn request(address: SocketAddr, cookie: Option<&str>) -> ClientRequestBuilder {
    let uri: tungstenite::http::Uri = format!("ws://{address}/termws").parse().unwrap();
    let request = ClientRequestBuilder::new(uri);
    match cookie {
        Some(cookie) => request.with_header("Cookie", cookie),
        None => request,
    }
}

/// Open a socket and send the first size.
fn open(address: SocketAddr, cookie: &str, columns: u16, rows: u16) -> Ws {
    let (mut socket, response) = connect(request(address, Some(cookie))).unwrap();
    assert_eq!(response.status().as_u16(), 101);
    if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
        stream.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    }
    let size = format!(r#"{{"type":"resize","cols":{columns},"rows":{rows}}}"#);
    socket.send(Message::Text(size.into())).unwrap();
    socket
}

/// What a socket gives within 30 s, until `want` is in its bytes (`Ok`) or it closes first (`Err` with the reason).
fn read_until(socket: &mut Ws, seen: &mut Vec<u8>, want: &str) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let found = |seen: &[u8]| seen.windows(want.len()).any(|window| window == want.as_bytes());
    while !found(seen) {
        assert!(
            Instant::now() < deadline,
            "{want:?} never came: {}",
            String::from_utf8_lossy(seen)
        );
        match socket.read() {
            Ok(Message::Binary(bytes)) => seen.extend_from_slice(&bytes),
            Ok(Message::Close(frame)) => return Err(frame.map(|frame| frame.reason.to_string()).unwrap_or_default()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(err))
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(err) => return Err(format!("read: {err}")),
        }
    }
    Ok(())
}

/// A user in a group that grants nothing (password moqui, as john.doe): the Terminal is for every user of the
/// organization, not only ADMIN.
const PLAIN_USER: &str = r#"<entity-facade-xml type="seed">
    <moqui.security.UserAccount userId="PLAIN_USER" username="plain.user" userFullName="Plain User"
        currentPassword="16ac58bbfa332c1c55bd98b53e60720bfa90d394" passwordHashType="SHA"/>
    <moqui.security.UserGroup userGroupId="PLAIN_USERS" description="A group with no grants"/>
    <moqui.security.UserGroupMember userGroupId="PLAIN_USERS" userId="PLAIN_USER" fromDate="1265184000000"/>
    <moqui.security.UserAccount userId="OUTSIDE_USER" username="outside.user" userFullName="In No Group"
        currentPassword="16ac58bbfa332c1c55bd98b53e60720bfa90d394" passwordHashType="SHA"/>
</entity-facade-xml>"#;

/// The Terminal screen rendered, with its authorization: a `.qvt` request naming the client modes, as
/// `moqui.loadComponent` sends one, answers the qvue component. (`/apps/Terminal.qvue` is the file beside the screen,
/// served as content.)
fn terminal_screen(address: SocketAddr, cookie: &str) -> (u16, Vec<(String, String)>, String) {
    crate::common::exchange(
        address,
        &crate::common::http_request(
            "GET",
            "/apps/Terminal.qvt",
            &[("Cookie", cookie), ("X-Moqui-Client-Modes", "qvue,qjs")],
            "",
        ),
    )
}

#[test]
fn the_browser_terminal_runs_the_apps_as_the_signed_in_user() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start_with_conf_properties(
        "termws",
        Some(PLAIN_USER),
        r#"<terminal max-sessions-per-user="1"/>"#,
        &[],
    );
    let address = gate.server.address();

    // No session cookie, or one that is not a session: no socket.
    for cookie in [None, Some("moqui.session=not-a-session")] {
        match connect(request(address, cookie)) {
            Err(tungstenite::Error::Http(response)) => assert_eq!(response.status().as_u16(), 401),
            Ok(_) => panic!("the terminal socket opened without a session"),
            Err(err) => panic!("expected HTTP 401, got {err}"),
        }
    }

    // A user with no permissions may open the Terminal screen and its socket, as the account menu offers it to all.
    let plain = crate::common::sign_in(address, "plain.user", "moqui");
    gate.server.factory().flush_sessions().unwrap();
    let (status, _, component) = terminal_screen(address, &plain);
    assert_eq!(status, 200, "{component}");
    let mut socket = open(address, &plain, 120, 40);
    let mut seen = Vec::new();
    read_until(&mut socket, &mut seen, "plain.user").unwrap();
    // SEC-FIL-201: a message over 1 MiB is not taken whole; it closes the socket (the send may already fail for it)
    let _ = socket.send(Message::Binary(vec![b' '; 1024 * 1024 + 1].into()));
    read_until(&mut socket, &mut seen, "never").unwrap_err();
    drop(socket);

    let cookie = crate::common::sign_in(address, "john.doe", "moqui");
    gate.server.factory().flush_sessions().unwrap();

    // The shell's config names the Terminal screen and loads the terminal's store, which opens the socket, and the
    // screen shows a session through the store's view.
    let get = |path: &str| {
        crate::common::exchange(
            address,
            &crate::common::http_request("GET", path, &[("Cookie", &cookie)], ""),
        )
    };
    let (status, _, shell) = get("/qapps");
    assert_eq!(status, 200, "{shell}");
    assert!(shell.contains(r#""terminalUrl":"/qapps/Terminal""#), "{shell}");
    assert!(shell.contains("/js/WebrootTerminal.js"), "{shell}");
    let (status, _, component) = terminal_screen(address, &cookie);
    assert_eq!(status, 200, "{component}");
    assert!(component.contains("m-terminal-view"), "{component}");
    let mut socket = open(address, &cookie, 120, 40);
    let mut seen = Vec::new();
    read_until(&mut socket, &mut seen, "\x1b[?1049h").unwrap();
    read_until(&mut socket, &mut seen, "john.doe").unwrap();
    // True color, from the terminal the socket describes.
    read_until(&mut socket, &mut seen, "38;2;").unwrap();

    // A second terminal of the same user is past terminal max-sessions-per-user (1): the close reason says so.
    let mut second = open(address, &cookie, 120, 40);
    let reason = read_until(&mut second, &mut Vec::new(), "never").unwrap_err();
    assert!(reason.contains("max-sessions-per-user"), "{reason}");

    // A resize redraws whole; Ctrl+Q ends the session, the terminal put back, and the socket closes.
    socket
        .send(Message::Text(r#"{"type":"resize","cols":160,"rows":50}"#.into()))
        .unwrap();
    let mark = seen.len();
    let mut after = seen.split_off(mark);
    read_until(&mut socket, &mut after, "\x1b[2J").unwrap();
    seen.extend(after);
    socket.send(Message::Binary(b"\x11".to_vec().into())).unwrap();
    let reason = read_until(&mut socket, &mut seen, "never").unwrap_err();
    assert_eq!(reason, "the session ended");
    assert!(seen.ends_with(b"\x1b[?1049l"), "the terminal is put back");
}

/// The terminal is for the organization's people: an account in no group gets no socket and no session, and the shell
/// offers it none; one that is taken out of its last group loses the terminal it has open at the next check.
#[test]
fn an_account_from_outside_gets_no_terminal_and_loses_an_open_one() {
    if !crate::common::own_process() {
        return;
    }
    const REFUSED: &str = "the terminal is not open to this account";
    moqui_host::set_recheck_for_tests(Duration::from_millis(500));
    let gate = crate::common::start_with_conf_properties("termws-outside", Some(PLAIN_USER), "", &[]);
    let address = gate.server.address();
    let outside = Page::signed_in(address, "outside.user");
    let plain = Page::signed_in(address, "plain.user");
    gate.server.factory().flush_sessions().unwrap();

    match connect(request(address, Some(outside.cookie()))) {
        Err(tungstenite::Error::Http(response)) => assert_eq!(response.status().as_u16(), 403),
        Ok(_) => panic!("the terminal socket opened for an account from outside"),
        Err(err) => panic!("expected HTTP 403, got {err}"),
    }
    for (name, body) in [
        ("options", None),
        ("sessions", None),
        ("open", Some(serde_json::json!({"kind": "apps"}))),
    ] {
        let refused = outside.call(name, body);
        assert_eq!(refused["reasonCode"], "notAvailable", "{name}: {refused}");
        assert!(refused["sessionId"].is_null(), "{name}: {refused}");
    }
    let shell = |page: &Page| {
        let asked = crate::common::http_request("GET", "/qapps", &[("Cookie", page.cookie())], "");
        crate::common::exchange(address, &asked).2
    };
    for (page, is_offered) in [(&outside, false), (&plain, true)] {
        let html = shell(page);
        assert_eq!(html.contains(r#""terminalUrl":"/qapps/Terminal""#), is_offered);
        assert_eq!(html.contains("/js/WebrootTerminal.js"), is_offered);
    }

    let mut socket = open(address, plain.cookie(), 120, 40);
    let mut seen = Vec::new();
    read_until(&mut socket, &mut seen, "plain.user").unwrap();
    {
        let factory = gate.server.factory();
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        let member = facade
            .find("moqui.security.UserGroupMember")
            .unwrap()
            .eq("userId", moqui_lib::object::Value::string("PLAIN_USER"))
            .one()
            .unwrap()
            .expect("plain.user is in a group");
        let mut ended = member.clone();
        ended.set("thruDate", moqui_core::user::now_value());
        ended.update(&facade).unwrap();
    }
    assert_eq!(read_until(&mut socket, &mut seen, "never").unwrap_err(), REFUSED);
}

/// Read `socket` on a thread of its own until it closes: when it did, and the close reason (a close frame's, or the
/// read's error).
fn closed_at(mut socket: Ws) -> std::thread::JoinHandle<(Instant, String)> {
    std::thread::spawn(move || {
        if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
            stream.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            match socket.read() {
                Ok(Message::Close(frame)) => {
                    return (
                        Instant::now(),
                        frame.map(|frame| frame.reason.to_string()).unwrap_or_default(),
                    )
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(err))
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(err) => return (Instant::now(), format!("read: {err}")),
            }
        }
        (Instant::now(), "never closed".to_string())
    })
}

/// A stop closes every kind of upgraded socket at once (HL-027: the HTTP listener's drain waits for them): a terminal
/// running a session, one still waiting for the page's size, and an XMPP WebSocket; so the stop does not wait out the
/// shutdown timeout.
#[test]
fn a_stop_closes_terminal_and_xmpp_websockets_at_once() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start_with_conf_properties(
        "termws-stop",
        Some(PLAIN_USER),
        // the websocket alone, no client port, as before the written ports (plans/archive/Runtime-Config.md §3.2)
        r#"<xmpp-server port="" tls-port=""/>"#,
        &[
            ("moqui_conf__xmpp_server__enabled", "true"),
            ("moqui_conf__xmpp_server__domain", "stop.example"),
            ("moqui_conf__xmpp_server__websocket_enabled", "true"),
        ],
    );
    let address = gate.server.address();
    let cookie = crate::common::sign_in(address, "john.doe", "moqui");
    let plain = crate::common::sign_in(address, "plain.user", "moqui");
    gate.server.factory().flush_sessions().unwrap();
    let mut running = open(address, &cookie, 120, 40);
    read_until(&mut running, &mut Vec::new(), "john.doe").unwrap();
    let (waiting, response) = connect(request(address, Some(&plain))).unwrap();
    assert_eq!(response.status().as_u16(), 101);
    let uri: tungstenite::http::Uri = format!("ws://{address}/xmpp-websocket").parse().unwrap();
    let (xmpp, response) = connect(ClientRequestBuilder::new(uri).with_sub_protocol("xmpp")).unwrap();
    assert_eq!(response.status().as_u16(), 101);
    let readers = [closed_at(running), closed_at(waiting), closed_at(xmpp)];
    let stopping = Instant::now();
    drop(gate);
    let stopped = stopping.elapsed();
    for (kind, reader) in ["running terminal", "waiting terminal", "XMPP"].iter().zip(readers) {
        let (at, reason) = reader.join().unwrap();
        let after = at.saturating_duration_since(stopping);
        assert!(
            after < Duration::from_secs(1),
            "the {kind} socket closed {after:?} after the stop: {reason}"
        );
        if kind.contains("terminal") {
            assert_eq!(reason, "the server is stopping", "{kind}");
        }
    }
    assert!(stopped < Duration::from_secs(15), "the stop took {stopped:?}");
}

/// The page's session token and a JSON call of the Terminal screen's transitions, as the store makes them.
pub(crate) struct Page {
    address: SocketAddr,
    cookie: String,
    token: String,
}

impl Page {
    pub(crate) fn signed_in(address: SocketAddr, username: &str) -> Self {
        let cookie = crate::common::sign_in(address, username, "moqui");
        let (status, _, html) = crate::common::exchange(
            address,
            &crate::common::http_request("GET", "/qapps", &[("Cookie", &cookie)], ""),
        );
        assert_eq!(status, 200, "{html}");
        let token = crate::common::session_token(&html).expect("the shell carries the session token");
        Self { address, cookie, token }
    }

    pub(crate) fn call(&self, name: &str, body: Option<serde_json::Value>) -> serde_json::Value {
        self.call_with(name, body, &[])
    }

    /// A call with more headers: a proxy's, to look like a request from another machine.
    fn call_with(&self, name: &str, body: Option<serde_json::Value>, more: &[(&str, &str)]) -> serde_json::Value {
        let path = format!("/apps/Terminal/{name}");
        let (status, _, text) = match body {
            Some(mut body) => {
                body["moquiSessionToken"] = serde_json::Value::String(self.token.clone());
                crate::common::exchange(
                    self.address,
                    &crate::common::http_request(
                        "POST",
                        &path,
                        &[
                            &[
                                ("Cookie", self.cookie.as_str()),
                                ("Content-Type", "application/json"),
                                ("X-CSRF-Token", self.token.as_str()),
                                // the page's own origin, as a browser sends it on a POST
                                ("Origin", "http://localhost"),
                            ][..],
                            more,
                        ]
                        .concat(),
                        &body.to_string(),
                    ),
                )
            }
            None => crate::common::exchange(
                self.address,
                &crate::common::http_request(
                    "GET",
                    &path,
                    &[&[("Cookie", self.cookie.as_str())][..], more].concat(),
                    "",
                ),
            ),
        };
        assert_eq!(status, 200, "{name}: {text}");
        serde_json::from_str(&text).unwrap_or_else(|err| panic!("{name}: {err}: {text}"))
    }

    /// Attach a socket to the kept session `id`, as a page that drew `have` of its bytes.
    pub(crate) fn attach(&self, id: &str, have: Option<u64>) -> Ws {
        self.attach_query(&format!("session={id}"), have)
    }

    pub(crate) fn cookie(&self) -> &str {
        &self.cookie
    }

    /// A GET of the Terminal screen's transition `name` (with its query), as text.
    pub(crate) fn get_text(&self, name: &str) -> String {
        let (status, _, text) = crate::common::exchange(
            self.address,
            &crate::common::http_request(
                "GET",
                &format!("/apps/Terminal/{name}"),
                &[("Cookie", self.cookie.as_str())],
                "",
            ),
        );
        assert_eq!(status, 200, "{name}: {text}");
        text
    }

    /// Attach a window that only watches the session `id` (`observe=1`).
    pub(crate) fn observe(&self, id: &str) -> Ws {
        self.attach_query(&format!("session={id}&observe=1"), None)
    }

    /// Attach to a thread terminal asking to start it again when its program ended (plans/archive/Terminal-Fancy2.md §4.7).
    pub(crate) fn attach_restart(&self, id: &str) -> Ws {
        let uri: tungstenite::http::Uri = format!("ws://{}/termws?session={id}", self.address).parse().unwrap();
        let request = ClientRequestBuilder::new(uri)
            .with_header("Cookie", &self.cookie)
            .with_header("Origin", format!("http://{}", self.address));
        let (mut socket, _) = connect(request).unwrap();
        if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
            stream.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        }
        let attach = serde_json::json!({"type": "attach", "cols": 100, "rows": 30, "have": null, "restart": true});
        socket.send(Message::Text(attach.to_string().into())).unwrap();
        socket
    }

    fn attach_query(&self, query: &str, have: Option<u64>) -> Ws {
        let uri: tungstenite::http::Uri = format!("ws://{}/termws?{query}", self.address).parse().unwrap();
        let request = ClientRequestBuilder::new(uri)
            .with_header("Cookie", &self.cookie)
            .with_header("Origin", format!("http://{}", self.address));
        let (mut socket, response) = connect(request).unwrap();
        assert_eq!(response.status().as_u16(), 101);
        if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
            stream.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        }
        let attach = serde_json::json!({"type": "attach", "cols": 100, "rows": 30, "have": have});
        socket.send(Message::Text(attach.to_string().into())).unwrap();
        socket
    }
}

/// The text messages and bytes a socket gives until `want` is in its bytes, or its close reason.
pub(crate) fn read_messages_until(socket: &mut Ws, want: &str) -> Result<(Vec<String>, Vec<u8>), String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut texts = Vec::new();
    let mut seen = Vec::new();
    while !seen.windows(want.len()).any(|window| window == want.as_bytes()) {
        assert!(
            Instant::now() < deadline,
            "{want:?} never came: {}",
            String::from_utf8_lossy(&seen)
        );
        match socket.read() {
            Ok(Message::Binary(bytes)) => seen.extend_from_slice(&bytes),
            Ok(Message::Text(text)) => texts.push(text.to_string()),
            Ok(Message::Close(frame)) => return Err(frame.map(|frame| frame.reason.to_string()).unwrap_or_default()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(err))
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(err) => return Err(format!("read: {err}")),
        }
    }
    Ok((texts, seen))
}

/// A kept apps session (plans/archive/Terminal-Fancy.md §5): opened by the screen's transition, it outlives its socket,
/// draws its whole screen again for the next one, is its own user's only, counts toward the limits, and ends when
/// closed.
#[test]
fn a_kept_session_outlives_its_socket_and_draws_again_on_reattach() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start_with_conf_properties(
        "termws-kept",
        Some(PLAIN_USER),
        r#"<terminal max-sessions-per-user="1"/>"#,
        &[],
    );
    let address = gate.server.address();
    let page = Page::signed_in(address, "john.doe");
    let plain = Page::signed_in(address, "plain.user");
    gate.server.factory().flush_sessions().unwrap();

    let options = page.call("options", None);
    assert_eq!(options["options"]["kinds"][0], "apps", "{options}");
    let opened = page.call(
        "open",
        Some(serde_json::json!({"kind": "apps", "cols": 100, "rows": 30})),
    );
    let id = opened["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("{opened}"))
        .to_string();
    // the limit is the answer of the second open
    let refused = page.call("open", Some(serde_json::json!({"kind": "apps"})));
    assert_eq!(refused["reasonCode"], "limit", "{refused}");
    assert!(
        refused["errors"]
            .as_str()
            .unwrap_or_default()
            .contains("max-sessions-per-user"),
        "{refused}"
    );

    let mut socket = page.attach(&id, None);
    let (texts, _) = read_messages_until(&mut socket, "john.doe").unwrap();
    assert!(
        texts[0].contains(r#""type":"attached""#) && texts[0].contains(r#""kind":"apps""#),
        "{texts:?}"
    );
    drop(socket);

    // the session goes on with no window, and the next window gets its whole screen
    let listed = page.call("sessions", None);
    assert_eq!(listed["sessions"][0]["id"], id.as_str(), "{listed}");
    let mut again = page.attach(&id, None);
    let (_, bytes) = read_messages_until(&mut again, "john.doe").unwrap();
    let screen = String::from_utf8_lossy(&bytes);
    assert!(
        screen.contains("\x1b[?1049h") && screen.contains("\x1b[2J"),
        "drawn again: {screen:?}"
    );

    // another user's id answers as one that does not exist
    let mut other = plain.attach(&id, None);
    assert_eq!(
        read_messages_until(&mut other, "never").unwrap_err(),
        "no such terminal session"
    );
    assert!(plain.call("sessions", None)["sessions"].as_array().unwrap().is_empty());

    // a second window takes the session; the first is told
    let mut taker = page.attach(&id, None);
    assert_eq!(
        read_messages_until(&mut again, "never").unwrap_err(),
        "opened elsewhere"
    );
    read_messages_until(&mut taker, "john.doe").unwrap();

    page.call("close", Some(serde_json::json!({"sessionId": id})));
    let reason = read_messages_until(&mut taker, "never").unwrap_err();
    assert_eq!(reason, "the session was ended");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !page.call("sessions", None)["sessions"].as_array().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "an ended apps session is not kept");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The `moqui>` command line in the browser (plans/archive/Terminal-Fancy.md §6, §8): on a dev instance for a user with
/// SSH_SHELL, from this machine; refused to a user without it and to a request through a proxy while remote is off; a
/// window that comes back goes on with nothing repeated; an audit row is written.
#[test]
fn the_command_line_opens_on_a_dev_instance_for_a_user_with_ssh_shell() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start_with_conf_properties(
        "termws-command",
        Some(PLAIN_USER),
        "",
        &[("moqui_conf__instance__purpose", "dev")],
    );
    let address = gate.server.address();
    let page = Page::signed_in(address, "john.doe");
    let plain = Page::signed_in(address, "plain.user");
    gate.server.factory().flush_sessions().unwrap();

    let options = page.call("options", None);
    assert!(
        options["options"]["kinds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|kind| kind == "command"),
        "{options}"
    );
    let refused = plain.call("open", Some(serde_json::json!({"kind": "command"})));
    assert_eq!(refused["reasonCode"], "notAvailable", "{refused}");
    assert_eq!(
        plain.call("options", None)["options"]["kinds"],
        serde_json::json!(["apps"])
    );
    // through a proxy is another machine, and remote is off
    let proxied = page.call_with(
        "open",
        Some(serde_json::json!({"kind": "command"})),
        &[("X-Forwarded-For", "203.0.113.5")],
    );
    assert_eq!(proxied["reasonCode"], "notAvailable", "{proxied}");

    let opened = page.call(
        "open",
        Some(serde_json::json!({"kind": "command", "cols": 100, "rows": 30})),
    );
    let id = opened["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("{opened}"))
        .to_string();
    let mut socket = page.attach(&id, None);
    let (_, first) = read_messages_until(&mut socket, "moqui> ").unwrap();
    socket.send(Message::Binary(b"status\r".to_vec().into())).unwrap();
    let (_, mut more) = read_messages_until(&mut socket, "user john.doe").unwrap();
    // let the prompt come back before leaving
    let after = String::from_utf8_lossy(&more)
        .rsplit("user john.doe")
        .next()
        .unwrap_or_default()
        .to_string();
    if !after.contains("moqui> ") {
        more.extend(read_messages_until(&mut socket, "moqui> ").unwrap().1);
    }
    let drawn = (first.len() + more.len()) as u64;
    drop(socket);

    // back with all it drew: nothing is repeated, and the history has the line
    let mut back = page.attach(&id, Some(drawn));
    back.send(Message::Binary(b"\x1b[A".to_vec().into())).unwrap();
    let (texts, bytes) = read_messages_until(&mut back, "status").unwrap();
    assert!(texts[0].contains(r#""reset":false"#), "{texts:?}");
    assert!(
        !String::from_utf8_lossy(&bytes).contains("user john.doe"),
        "repeated: {:?}",
        String::from_utf8_lossy(&bytes)
    );

    // the audit row, read at the prompt itself
    back.send(Message::Binary(
        b"\x15entity moqui.terminal.TerminalSession\r".to_vec().into(),
    ))
    .unwrap();
    let (_, listed) = read_messages_until(&mut back, &id).unwrap();
    assert!(
        String::from_utf8_lossy(&listed).contains("\"kind\": \"command\""),
        "{}",
        String::from_utf8_lossy(&listed)
    );

    // another user's attach finds nothing
    let mut other = plain.attach(&id, None);
    assert_eq!(
        read_messages_until(&mut other, "never").unwrap_err(),
        "no such terminal session"
    );

    // the username another account's now: `apps` at the prompt is not that account's, its first call as every line
    rename(&gate, "EX_JOHN_DOE", "john.was");
    rename(&gate, "PLAIN_USER", "john.doe");
    back.send(Message::Binary(b"\x15status\r".to_vec().into())).unwrap();
    read_messages_until(&mut back, "another username now").unwrap();
    back.send(Message::Binary(b"apps\r".to_vec().into())).unwrap();
    let (_, drawn) = read_messages_until(&mut back, "another username").unwrap();
    assert!(
        !String::from_utf8_lossy(&drawn).contains("Plain User"),
        "{}",
        String::from_utf8_lossy(&drawn)
    );
}

/// Give the account `user_id` another username.
fn rename(gate: &crate::common::Gate, user_id: &str, username: &str) {
    let context = gate.server.factory().new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let facade = gate.server.factory().entity().unwrap();
    let mut account = facade
        .find("moqui.security.UserAccount")
        .unwrap()
        .eq("userId", moqui_lib::object::Value::string(user_id))
        .one()
        .unwrap()
        .unwrap_or_else(|| panic!("no account {user_id}"));
    account.set("username", moqui_lib::object::Value::string(username));
    account.update(&facade).unwrap();
}

/// The browser terminal's helpers, for the host sessions of these tests: the server runs this test binary with this
/// test's name (`terminal_exec_helper`), and with the program in its environment this becomes it (`term-exec`), or with
/// a holder's directory the holder (`term-hold`). Run on its own, it does nothing.
#[test]
fn term_exec_helper() {
    let mode = if std::env::var_os("MOQUI_TERM_EXEC").is_some() {
        "term-exec"
    } else if std::env::var_os("MOQUI_TERM_HOLD").is_some() {
        "term-hold"
    } else {
        return;
    };
    let status = moqui_host::terminal_helper(&[mode.to_string()]).unwrap_or(127);
    std::process::exit(status);
}

/// The `terminal_exec_helper` property that runs [`term_exec_helper`].
pub fn helper_property() -> (&'static str, String) {
    let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
    let command = serde_json::json!([
        exe,
        "termws::term_exec_helper",
        "--exact",
        "--quiet",
        "--nocapture",
        "--test-threads",
        "1"
    ]);
    ("terminal_exec_helper", command.to_string())
}

/// The Terminal screen with a transition that passes a host session's first `input` too, as the Dev AIDE's Run locally
/// calls `open#TerminalSession` from its own transition (the Terminal's `open` takes no input from the page).
const OPEN_WITH_INPUT: &str = r#"<screen-extend>
    <transition name="openWithInput" method="post" begin-transaction="false" authz-action="view">
        <actions><script>ec.resource.script('component://framework/service/org/moqui/terminal/TerminalWeb.js').execute('web', {verb: 'open#TerminalSession', names: ['kind', 'profileName', 'cols', 'rows', 'input']})</script></actions>
        <default-response type="none"/>
    </transition>
</screen-extend>
"#;

/// A host session (plans/archive/Terminal-Fancy.md §7): a program on a pty for a user with TERMINAL_HOST on a dev
/// instance, refused to one without; it echoes, takes the window's size, replays its output to a window that comes
/// back, and ends with its exit status. One opened with `input` runs it as typed, and its output shows what it ran. The
/// pty is Unix's: this module is `cfg(unix)`, as the host sessions are, so Windows, with no host session, has none to
/// test.
#[test]
fn a_host_session_runs_a_program_on_a_pty() {
    if !crate::common::own_process() {
        return;
    }
    let helper = helper_property();
    let gate = crate::common::start_with_conf_files(
        "termws-host",
        Some(PLAIN_USER),
        r#"<terminal><host-profile name="plain" title="Plain sh" command="sh"/></terminal>"#,
        &[("moqui_conf__instance__purpose", "dev"), (helper.0, &helper.1)],
        &[
            (
                "components/addon/term-input/component.xml",
                r#"<component name="term-input"/>"#,
            ),
            (
                "components/addon/term-input/screen-extend/webroot/screen/webroot/apps/Terminal.xml",
                OPEN_WITH_INPUT,
            ),
        ],
    );
    let address = gate.server.address();
    let page = Page::signed_in(address, "john.doe");
    let plain = Page::signed_in(address, "plain.user");
    gate.server.factory().flush_sessions().unwrap();

    let options = page.call("options", None);
    let profiles = options["options"]["profiles"].as_array().unwrap();
    assert!(profiles.iter().any(|profile| profile["name"] == "plain"), "{options}");
    let refused = plain.call(
        "open",
        Some(serde_json::json!({"kind": "host", "profileName": "plain"})),
    );
    assert_eq!(refused["reasonCode"], "notAvailable", "{refused}");

    let opened = page.call(
        "open",
        Some(serde_json::json!({"kind": "host", "profileName": "plain", "cols": 100, "rows": 30})),
    );
    let id = opened["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("{opened}"))
        .to_string();
    let mut socket = page.attach(&id, None);
    socket
        .send(Message::Binary(b"echo hi-$((1+2))\r".to_vec().into()))
        .unwrap();
    read_messages_until(&mut socket, "hi-3").unwrap();
    socket.send(Message::Binary(b"stty size\r".to_vec().into())).unwrap();
    read_messages_until(&mut socket, "30 100").unwrap();
    let resize = serde_json::json!({"type": "resize", "cols": 120, "rows": 40});
    socket.send(Message::Text(resize.to_string().into())).unwrap();
    socket.send(Message::Binary(b"stty size\r".to_vec().into())).unwrap();
    read_messages_until(&mut socket, "40 120").unwrap();
    drop(socket);

    // a window that comes back with nothing drawn gets the output again
    let mut back = page.attach(&id, None);
    let (texts, _) = read_messages_until(&mut back, "hi-3").unwrap();
    assert!(
        texts[0].contains(r#""reset":true"#) && texts[0].contains(r#""kind":"host""#),
        "{texts:?}"
    );
    // the session ends with its program, though a job it left in the background still holds the terminal (sh passes
    // no hang-up to its jobs)
    back.send(Message::Binary(b"sleep 20 &\r".to_vec().into())).unwrap();
    back.send(Message::Binary(b"exit 3\r".to_vec().into())).unwrap();
    let mut ended = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    let reason = loop {
        assert!(
            Instant::now() < deadline,
            "the session did not end with its program: {ended:?}"
        );
        match back.read() {
            Ok(Message::Text(text)) => ended.push(text.to_string()),
            Ok(Message::Close(frame)) => break frame.map(|frame| frame.reason.to_string()).unwrap_or_default(),
            Ok(_) => {}
            Err(tungstenite::Error::Io(err))
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(err) => panic!("{err}"),
        }
    };
    assert!(reason.contains("status 3"), "{reason}");
    assert!(
        ended
            .iter()
            .any(|text| text.contains(r#""type":"ended""#) && text.contains(r#""status":3"#)),
        "{ended:?}"
    );
    // an ended host session stays listed, with its status
    let listed = page.call("sessions", None);
    let session = listed["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["id"] == id.as_str())
        .cloned();
    assert_eq!(
        session.map(|session| session["exitStatus"].clone()),
        Some(serde_json::json!(3)),
        "{listed}"
    );

    // a session opened with input runs it as typed: the shell's output is what the line computes, beside its echo
    let opened = page.call(
        "openWithInput",
        Some(serde_json::json!({"kind": "host", "profileName": "plain", "input": "echo in-$((2+3))\n"})),
    );
    let id = opened["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("{opened}"))
        .to_string();
    let mut socket = page.attach(&id, None);
    let (_, seen) = read_messages_until(&mut socket, "in-5").unwrap();
    assert!(
        String::from_utf8_lossy(&seen).contains("echo in-$((2+3))"),
        "the input as typed: {}",
        String::from_utf8_lossy(&seen)
    );
    socket.send(Message::Binary(b"exit\r".to_vec().into())).unwrap();
}

/// The Terminal screen with transitions for the driving services, as a program's page would call them.
const DRIVE_TRANSITIONS: &str = r#"<screen-extend>
    <transition name="send" method="post" begin-transaction="false" authz-action="view">
        <actions><script>ec.resource.script('component://framework/service/org/moqui/terminal/TerminalWeb.js').execute('web', {verb: 'send#TerminalInput', names: ['sessionId', 'text', 'keys']})</script></actions>
        <default-response type="none"/>
    </transition>
    <transition name="wait" method="post" begin-transaction="false" authz-action="view">
        <actions><script>ec.resource.script('component://framework/service/org/moqui/terminal/TerminalWeb.js').execute('web', {verb: 'wait#TerminalSession', names: ['sessionId', 'pattern', 'prompt', 'timeoutSeconds']})</script></actions>
        <default-response type="none"/>
    </transition>
    <transition name="events" read-only="true" begin-transaction="false">
        <actions><script>ec.resource.script('component://framework/service/org/moqui/terminal/TerminalWeb.js').execute('web', {verb: 'find#TerminalEvents', names: ['sessionId', 'after']})</script></actions>
        <default-response type="none"/>
    </transition>
</screen-extend>
"#;

/// Sessions driven by a program (plans/archive/Terminal-Fancy2.md §4.3): a shell typed into, waited on and read as text through
/// the services, by its user; and through the REST by the session's own token from inside it, which reaches the user's
/// shells and nothing with a wrong token. Another user's session answers as one that does not exist.
#[test]
fn a_shell_is_driven_through_the_services_and_by_its_token() {
    if !crate::common::own_process() {
        return;
    }
    let helper = helper_property();
    let gate = crate::common::start_with_conf_files(
        "termws-drive",
        Some(PLAIN_USER),
        r#"<terminal><host-profile name="plain" title="Plain sh" command="sh"/></terminal>"#,
        &[("moqui_conf__instance__purpose", "dev"), (helper.0, &helper.1)],
        &[
            (
                "components/addon/term-drive/component.xml",
                r#"<component name="term-drive"/>"#,
            ),
            (
                "components/addon/term-drive/screen-extend/webroot/screen/webroot/apps/Terminal.xml",
                DRIVE_TRANSITIONS,
            ),
        ],
    );
    let address = gate.server.address();
    let page = Page::signed_in(address, "john.doe");
    let plain = Page::signed_in(address, "plain.user");
    gate.server.factory().flush_sessions().unwrap();
    let opened = page.call(
        "open",
        Some(serde_json::json!({"kind": "host", "profileName": "plain", "cols": 80, "rows": 24})),
    );
    let id = opened["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("{opened}"))
        .to_string();

    // the first prompt first: keys typed before it are echoed ahead of it, and the output then follows the prompt; a
    // line ending in `$` is the prompt, `$ ` where sh prints that and `sh-3.2$ ` where it names itself (macOS)
    let prompted = page.call(
        "wait",
        Some(serde_json::json!({"sessionId": id, "pattern": "\\$\\s*$", "timeoutSeconds": 10})),
    );
    assert_eq!(prompted["matched"], "pattern", "{prompted}");
    let sent = page.call(
        "send",
        Some(serde_json::json!({"sessionId": id, "text": "echo drive-$((4+5))", "keys": "Enter"})),
    );
    assert!(sent["count"].as_u64().is_some(), "{sent}");
    let waited = page.call(
        "wait",
        Some(serde_json::json!({"sessionId": id, "pattern": "^drive-9$", "timeoutSeconds": 10})),
    );
    assert_eq!(waited["matched"], "pattern", "{waited}");
    let screen = page.call(&format!("screen?sessionId={id}&scope=last&lines=3"), None);
    let lines: Vec<&str> = screen["lines"]
        .as_array()
        .unwrap_or_else(|| panic!("{screen}"))
        .iter()
        .filter_map(|line| line.as_str())
        .collect();
    assert!(lines.contains(&"drive-9"), "{screen}");
    assert_eq!(screen["kind"], "host");
    let events = page.call(&format!("events?sessionId={id}&after=0"), None);
    assert!(events["events"].is_array(), "{events}");
    // another user's session is not there for them
    let refused = plain.call(&format!("screen?sessionId={id}"), None);
    assert_eq!(refused["reasonCode"], "notFound", "{refused}");
    // a bad key name is refused before anything is typed
    let bad = page.call("send", Some(serde_json::json!({"sessionId": id, "keys": "Hyper"})));
    assert_eq!(bad["reasonCode"], "badInput", "{bad}");

    // the shell's own token, from its environment: good on the REST from this machine, for this user's shells
    page.call(
        "send",
        Some(serde_json::json!({"sessionId": id, "text": "echo \"T=$MOQUI_TERMINAL_TOKEN\"", "keys": "Enter"})),
    );
    let waited = page.call(
        "wait",
        Some(serde_json::json!({"sessionId": id, "pattern": "^T=\\S+$", "timeoutSeconds": 10})),
    );
    assert_eq!(waited["matched"], "pattern", "the shell has its token: {waited}");
    let token = waited["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|line| line.as_str())
        .find_map(|line| line.strip_prefix("T="))
        .unwrap()
        .to_string();
    let rest = |token: &str| {
        crate::common::exchange(
            address,
            &crate::common::http_request(
                "GET",
                &format!("/rest/s1/moqui/terminal/{id}/screen?scope=last&lines=5"),
                &[
                    ("x-moqui-terminal-session", id.as_str()),
                    ("x-moqui-terminal-token", token),
                    ("Accept", "application/json"),
                ],
                "",
            ),
        )
    };
    let (status, _, text) = rest(&token);
    assert_eq!(status, 200, "{text}");
    let by_token: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|err| panic!("{err}: {text}"));
    assert!(
        by_token["lines"]
            .as_array()
            .is_some_and(|lines| lines.iter().any(|line| line == "drive-9")),
        "{by_token}"
    );
    let (_, _, text) = rest("not-the-token");
    assert!(!text.contains("drive-9"), "a wrong token reads nothing: {text}");
    // the token is its user's: good while their account is open
    let disabled = |flag: &str| {
        let factory = gate.server.factory();
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        let mut row = facade.make_value("moqui.security.UserAccount").unwrap();
        row.set("userId", moqui_lib::object::Value::string("EX_JOHN_DOE"));
        row.set("disabled", moqui_lib::object::Value::string(flag));
        row.update(&facade).unwrap();
    };
    disabled("Y");
    let (_, _, text) = rest(&token);
    assert!(
        !text.contains("drive-9"),
        "a closed account's token reads nothing: {text}"
    );
    disabled("N");
    assert!(rest(&token).2.contains("drive-9"));
    page.call(
        "send",
        Some(serde_json::json!({"sessionId": id, "text": "exit", "keys": "Enter"})),
    );
}

/// The answer of the terminal's socket at `path` to a GET of `target` with `headers`, as text.
fn over_socket(path: &std::path::Path, target: &str, headers: &[(&str, &str)]) -> String {
    use std::io::{Read, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(path).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    stream
        .write_all(crate::common::http_request("GET", target, headers, "").as_bytes())
        .unwrap();
    let mut text = Vec::new();
    stream.read_to_end(&mut text).unwrap();
    String::from_utf8_lossy(&text).into_owned()
}

/// The terminal's own socket (docs/ui/Terminal.md "Driving a session"): a shell is given its path, which takes the
/// shell's token for the terminal's resource and nothing else, a signed-in user's cookie neither; and the shell, held over
/// a restart, reaches by it a server that listens on no port, as the desktop app's node, where `moqui term` drives it.
#[test]
fn a_shell_reaches_a_server_with_no_port_by_the_terminals_socket() {
    use std::os::unix::fs::PermissionsExt;
    if !crate::common::own_process() {
        return;
    }
    let helper = helper_property();
    let gate = crate::common::start_with_conf_files(
        "term-socket",
        Some(PLAIN_USER),
        r#"<terminal><host-profile name="plain" title="Plain sh" command="sh"/></terminal>"#,
        &[("moqui_conf__instance__purpose", "dev"), (helper.0, &helper.1)],
        &[
            (
                "components/addon/term-drive/component.xml",
                r#"<component name="term-drive"/>"#,
            ),
            (
                "components/addon/term-drive/screen-extend/webroot/screen/webroot/apps/Terminal.xml",
                DRIVE_TRANSITIONS,
            ),
        ],
    );
    let socket = gate.runtime.join("tmp/term-drive/drive.sock");
    assert!(!socket.exists(), "none before a shell needs it");
    let page = Page::signed_in(gate.server.address(), "john.doe");
    let opened = page.call(
        "open",
        Some(serde_json::json!({"kind": "host", "profileName": "plain", "cols": 250, "rows": 24})),
    );
    let id = opened["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("{opened}"))
        .to_string();
    // the prompt first: what is typed before it comes out behind it, on its line
    let prompted = page.call(
        "wait",
        Some(serde_json::json!({"sessionId": id, "pattern": "\\$\\s*$", "timeoutSeconds": 10})),
    );
    assert_eq!(prompted["matched"], "pattern", "{prompted}");
    page.call(
        "send",
        Some(serde_json::json!({
            "sessionId": id, "text": "echo \"T=$MOQUI_TERMINAL_TOKEN S=$MOQUI_TERMINAL_SOCKET\"", "keys": "Enter"
        })),
    );
    let waited = page.call(
        "wait",
        Some(serde_json::json!({"sessionId": id, "pattern": "^T=\\S+ S=/\\S+$", "timeoutSeconds": 10})),
    );
    assert_eq!(waited["matched"], "pattern", "{waited}");
    let (token, given) = waited["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|line| line.as_str()?.strip_prefix("T=")?.split_once(" S="))
        .next_back()
        .unwrap();
    // the runtime's path may be by a link, as /tmp is on macOS
    let real = |path: &std::path::Path| path.canonicalize().unwrap();
    assert_eq!(real(std::path::Path::new(given)), real(&socket));
    let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&socket), 0o600);
    assert_eq!(mode(socket.parent().unwrap()), 0o700);

    let screen = format!("/rest/s1/moqui/terminal/{id}/screen?scope=last&lines=5");
    let signed = [
        ("x-moqui-terminal-session", id.as_str()),
        ("x-moqui-terminal-token", token),
        ("Accept", "application/json"),
    ];
    let read = over_socket(&socket, &screen, &signed);
    assert!(read.starts_with("HTTP/1.1 200") && read.contains("\"lines\""), "{read}");
    let wrong = [signed[0], ("x-moqui-terminal-token", "not-the-token"), signed[2]];
    let refused = over_socket(&socket, &screen, &wrong);
    assert!(!refused.contains("\"lines\""), "a wrong token reads nothing: {refused}");
    let by_cookie = over_socket(&socket, &screen, &[("Cookie", page.cookie()), signed[2]]);
    assert!(by_cookie.starts_with("HTTP/1.1 403"), "{by_cookie}");
    for other in ["/rest/s1/moqui/users", "/qapps", "/rest/s1/moqui/terminal/../users"] {
        let refused = over_socket(&socket, other, &signed);
        assert!(refused.starts_with("HTTP/1.1 403"), "{other}: {refused}");
    }

    // the same runtime with no port: the shell is held, and its socket is the new server's
    drop(gate.server);
    std::fs::create_dir_all(gate.runtime.join("db")).unwrap();
    std::os::unix::fs::symlink(&gate.cluster_dir, gate.runtime.join("db/embedded")).unwrap();
    let server = moqui_host::start_embedded_with(&gate.runtime, false).unwrap();
    assert!(server.tcp_ports().is_empty(), "{:?}", server.tcp_ports());
    std::env::set_var("MOQUI_TERMINAL_SESSION", &id);
    std::env::set_var("MOQUI_TERMINAL_TOKEN", token);
    std::env::set_var("MOQUI_TERMINAL_SOCKET", given);
    std::env::remove_var("MOQUI_TERMINAL_URL");
    let term = |args: &[&str]| {
        let args = ["term"].iter().chain(args).map(|arg| (*arg).to_string());
        moqui_host::dispatch(args).unwrap_or_else(|err| panic!("{err}"));
    };
    term(&["list"]);
    term(&["send", &id, "--keys", "Enter", "echo", "socket-$((4+5))"]);
    term(&["wait", &id, "--pattern", "^socket-9$", "--timeout", "10"]);
    let read = over_socket(&socket, &screen, &signed);
    assert!(read.contains("socket-9"), "{read}");
    term(&["send", &id, "--keys", "Enter", "exit"]);
    drop(server);
}

/// Viewers and sharing (plans/archive/Terminal-Fancy2.md §4.4): another user sees a shell only once its owner shares it, then
/// watches it beside the window that types, and what they type is dropped; typing in it is refused to a user without
/// TERMINAL_HOST; the owner's own second window may only watch; and a revoked share closes the user's window.
#[test]
fn a_shared_shell_is_watched_beside_its_writer_and_its_share_revoked() {
    if !crate::common::own_process() {
        return;
    }
    let helper = helper_property();
    let gate = crate::common::start_with_conf_files(
        "termws-share",
        Some(PLAIN_USER),
        r#"<terminal><host-profile name="plain" title="Plain sh" command="sh"/></terminal>"#,
        &[("moqui_conf__instance__purpose", "dev"), (helper.0, &helper.1)],
        &[],
    );
    let address = gate.server.address();
    let page = Page::signed_in(address, "john.doe");
    let plain = Page::signed_in(address, "plain.user");
    gate.server.factory().flush_sessions().unwrap();
    let opened = page.call(
        "open",
        Some(serde_json::json!({"kind": "host", "profileName": "plain", "cols": 100, "rows": 30})),
    );
    let id = opened["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("{opened}"))
        .to_string();
    let mut writer = page.attach(&id, None);
    writer
        .send(Message::Binary(b"echo first-$((1+1))\r".to_vec().into()))
        .unwrap();
    read_messages_until(&mut writer, "first-2").unwrap();

    // not shared: another user's id is no session at all
    let mut early = plain.attach(&id, None);
    assert_eq!(
        read_messages_until(&mut early, "never").unwrap_err(),
        "no such terminal session"
    );
    // typing needs the kind's permission, which plain.user has not got; watching does not
    let refused = page.call(
        "share",
        Some(serde_json::json!({"sessionId": id, "username": "plain.user", "write": "Y"})),
    );
    assert_eq!(refused["reasonCode"], "noPermission", "{refused}");
    let shared = page.call(
        "share",
        Some(serde_json::json!({"sessionId": id, "username": "plain.user"})),
    );
    assert_eq!(shared["session"]["shares"][0]["username"], "plain.user", "{shared}");
    let listed = plain.call("sessions", None);
    assert!(
        listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|session| session["id"] == id.as_str() && session["shared"] == true),
        "{listed}"
    );

    // the user watches: the replay, then what the writer's program prints; what they type is dropped
    let mut watcher = plain.attach(&id, None);
    let (texts, _) = read_messages_until(&mut watcher, "first-2").unwrap();
    assert!(
        texts[0].contains(r#""viewer":true"#) && texts[0].contains(r#""owner":"john.doe""#),
        "{texts:?}"
    );
    watcher
        .send(Message::Binary(b"echo leaked-$((3+3))\r".to_vec().into()))
        .unwrap();
    writer
        .send(Message::Binary(b"echo second-$((2+2))\r".to_vec().into()))
        .unwrap();
    read_messages_until(&mut watcher, "second-4").unwrap();
    let (_, seen) = read_messages_until(&mut writer, "second-4").unwrap();
    assert!(
        !String::from_utf8_lossy(&seen).contains("leaked-6"),
        "a watcher typed: {}",
        String::from_utf8_lossy(&seen)
    );
    // the owner's own window that only watches
    let mut own_view = page.observe(&id);
    let (texts, _) = read_messages_until(&mut own_view, "second-4").unwrap();
    assert!(texts[0].contains(r#""viewer":true"#), "{texts:?}");
    drop(own_view);

    // a share is one of the session's, by the account's id: another id takes nothing back
    let refused = page.call(
        "revoke",
        Some(serde_json::json!({"sessionId": id, "userId": "plain.user"})),
    );
    assert_eq!(refused["reasonCode"], "noShare", "{refused}");
    // revoked, whatever username the account has now: the user's window is let go, and the session is theirs no more
    assert_eq!(shared["session"]["shares"][0]["userId"], "PLAIN_USER", "{shared}");
    rename(&gate, "PLAIN_USER", "plain.renamed");
    let revoked = page.call(
        "revoke",
        Some(serde_json::json!({"sessionId": id, "userId": "PLAIN_USER"})),
    );
    assert_eq!(revoked["session"]["shares"], serde_json::json!([]), "{revoked}");
    assert_eq!(
        read_messages_until(&mut watcher, "never").unwrap_err(),
        "the share was revoked"
    );
    let listed = plain.call("sessions", None);
    assert!(
        !listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|session| session["id"] == id.as_str()),
        "{listed}"
    );
    writer.send(Message::Binary(b"exit\r".to_vec().into())).unwrap();
}

/// Recording forced by the conf (plans/archive/Terminal-Fancy2.md §4.5, D2): every host session is recorded from its start, its
/// owner cannot stop it, the file has its output and never what was typed beyond the echo, and nobody else plays it.
#[test]
fn a_forced_recording_cannot_be_stopped_and_plays_for_its_owner_alone() {
    if !crate::common::own_process() {
        return;
    }
    let helper = helper_property();
    let gate = crate::common::start_with_conf_files(
        "termws-record",
        Some(PLAIN_USER),
        r#"<terminal recording="always"><host-profile name="plain" title="Plain sh" command="sh"/></terminal>"#,
        &[("moqui_conf__instance__purpose", "dev"), (helper.0, &helper.1)],
        &[],
    );
    let address = gate.server.address();
    let page = Page::signed_in(address, "john.doe");
    let plain = Page::signed_in(address, "plain.user");
    gate.server.factory().flush_sessions().unwrap();
    assert_eq!(page.call("options", None)["options"]["recording"], "always");
    let opened = page.call(
        "open",
        Some(serde_json::json!({"kind": "host", "profileName": "plain"})),
    );
    assert_eq!(opened["session"]["recording"], true, "{opened}");
    assert_eq!(opened["session"]["recordingForced"], true, "{opened}");
    let id = opened["sessionId"].as_str().unwrap().to_string();
    let mut socket = page.attach(&id, None);
    // a query the program asks the terminal is left out of the recording
    socket
        .send(Message::Binary(
            b"printf 'q\\033[6nq'; echo; echo rec-$((6*7))\r".to_vec().into(),
        ))
        .unwrap();
    read_messages_until(&mut socket, "rec-42").unwrap();
    let refused = page.call("rename", Some(serde_json::json!({"sessionId": id, "record": "N"})));
    assert_eq!(refused["reasonCode"], "notStopped", "{refused}");
    let recordings = page.call("recordings", None);
    let recording = &recordings["recordings"][0];
    assert_eq!(recording["forced"], true, "{recordings}");
    let recording_id = recording["recordingId"].as_str().unwrap().to_string();
    let cast = page.get_text(&format!("recording?recordingId={recording_id}"));
    assert!(cast.contains("rec-42"), "{cast}");
    assert!(!cast.contains("\\u001b[6n"), "the query is left out: {cast}");
    // another user's request is as for none
    let (status, _, _) = crate::common::exchange(
        address,
        &crate::common::http_request(
            "GET",
            &format!("/apps/Terminal/recording?recordingId={recording_id}"),
            &[("Cookie", plain.cookie())],
            "",
        ),
    );
    assert_eq!(status, 404);
    assert!(plain.call("recordings", None)["recordings"]
        .as_array()
        .unwrap()
        .is_empty());
    socket.send(Message::Binary(b"exit\r".to_vec().into())).unwrap();
}

/// A service of the terminal as `username`, in the server's process: its answer as JSON, and its errors.
pub(crate) fn terminal_service(
    gate: &crate::common::Gate,
    username: &str,
    service: &str,
    parameters: &[(&str, &str)],
) -> (serde_json::Value, String) {
    let context = gate.server.factory().new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user(username).unwrap();
    let parameters: std::collections::BTreeMap<String, moqui_lib::object::Value> = parameters
        .iter()
        .map(|(name, value)| (name.to_string(), moqui_lib::object::Value::string(*value)))
        .collect();
    let out = moqui_core::service::sync(&format!("org.moqui.terminal.TerminalServices.{service}"), &parameters);
    let mut errors =
        moqui_core::context::ExecutionContext::with_current(|ec| ec.message().errors().join("; ")).unwrap_or_default();
    let out = match out {
        Ok(out) => out,
        Err(err) => {
            errors.push_str(err.message());
            Default::default()
        }
    };
    (
        moqui_lib::json::to_json(&moqui_lib::object::Value::Map(out.into_iter().collect())),
        errors,
    )
}

/// OS accounts (plans/archive/Terminal-Fancy2.md §4.6): with run-as="person", a user with no account is refused host sessions;
/// only an administrator with TERMINAL_HOST names one, and naming one again replaces it.
#[test]
fn run_as_person_refuses_a_user_with_no_os_account_and_an_administrator_names_one() {
    if !crate::common::own_process() {
        return;
    }
    let helper = helper_property();
    let gate = crate::common::start_with_conf_files(
        "termws-runas",
        Some(PLAIN_USER),
        r#"<terminal run-as="person"><host-profile name="plain" title="Plain sh" command="sh"/></terminal>"#,
        &[("moqui_conf__instance__purpose", "dev"), (helper.0, &helper.1)],
        &[],
    );
    let page = Page::signed_in(gate.server.address(), "john.doe");
    gate.server.factory().flush_sessions().unwrap();
    let refused = page.call(
        "open",
        Some(serde_json::json!({"kind": "host", "profileName": "plain"})),
    );
    assert_eq!(refused["reasonCode"], "noOsAccount", "{refused}");
    let (_, errors) = terminal_service(
        &gate,
        "plain.user",
        "store#TerminalOsAccount",
        &[("username", "plain.user"), ("osUsername", "plain")],
    );
    assert!(!errors.is_empty(), "not an administrator");
    let (_, errors) = terminal_service(
        &gate,
        "john.doe",
        "store#TerminalOsAccount",
        &[("username", "john.doe"), ("osUsername", "root")],
    );
    assert!(errors.contains("never root"), "{errors}");
    for account in ["jdoe", "johnd"] {
        let (_, errors) = terminal_service(
            &gate,
            "john.doe",
            "store#TerminalOsAccount",
            &[("username", "john.doe"), ("osUsername", account)],
        );
        assert!(errors.is_empty(), "{errors}");
    }
    let (listed, _) = terminal_service(&gate, "john.doe", "find#TerminalOsAccounts", &[]);
    let accounts = listed["accounts"].as_array().unwrap();
    assert_eq!(accounts.len(), 1, "{listed}");
    assert_eq!(accounts[0]["osUsername"], "johnd");
    terminal_service(
        &gate,
        "john.doe",
        "expire#TerminalOsAccount",
        &[("username", "john.doe")],
    );
    let (listed, _) = terminal_service(&gate, "john.doe", "find#TerminalOsAccounts", &[]);
    assert!(listed["accounts"].as_array().unwrap().is_empty(), "{listed}");

    // the mapping is the account's, by its id (plans/archive/Data-Model-Review.md, fault S1): an administrator renames the
    // account, which keeps its OS account, and gives the old username to a new account, which does not get it
    let (_, errors) = terminal_service(
        &gate,
        "john.doe",
        "store#TerminalOsAccount",
        &[("username", "john.doe"), ("osUsername", "johnd")],
    );
    assert!(errors.is_empty(), "{errors}");
    {
        let factory = gate.server.factory();
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        let old = facade
            .find("moqui.security.UserAccount")
            .unwrap()
            .eq("username", moqui_lib::object::Value::string("john.doe"))
            .one()
            .unwrap()
            .expect("john.doe");
        let old_id = moqui_lib::object::to_plain_string(old.get("userId").unwrap());
        let mut renamed = facade.make_value("moqui.security.UserAccount").unwrap();
        renamed.set("userId", moqui_lib::object::Value::string(&old_id));
        renamed.set("username", moqui_lib::object::Value::string("john.renamed"));
        renamed.update(&facade).unwrap();
        let mut taker = facade.make_value("moqui.security.UserAccount").unwrap();
        taker.set("userId", moqui_lib::object::Value::string("TERM_NAME_TAKER"));
        taker.set("username", moqui_lib::object::Value::string("john.doe"));
        for field in [
            "currentPassword",
            "passwordSalt",
            "passwordHashType",
            "passwordBase64",
            "passwordSetDate",
            "userFullName",
        ] {
            if let Some(value) = old.get(field) {
                taker.set(field, value.clone());
            }
        }
        taker.create(&facade).unwrap();
        // The renamed account still holds the administrative grants it assigns.
        moqui_core::user::internal_login_user("john.renamed").unwrap();
        // the same groups, so the new account may open host sessions and is refused for its OS account alone
        let groups = facade
            .find("moqui.security.UserGroupMember")
            .unwrap()
            .eq("userId", moqui_lib::object::Value::string(&old_id))
            .list()
            .unwrap();
        for group in groups.values() {
            let mut member = group.clone();
            member.set("userId", moqui_lib::object::Value::string("TERM_NAME_TAKER"));
            member.set_sequenced_id_primary(&facade).unwrap();
            member.create(&facade).unwrap();
        }
    }
    gate.server.factory().flush_sessions().unwrap();
    let (listed, _) = terminal_service(&gate, "john.renamed", "find#TerminalOsAccounts", &[]);
    let accounts = listed["accounts"].as_array().unwrap();
    assert_eq!(accounts.len(), 1, "{listed}");
    assert_eq!(
        accounts[0]["username"], "john.renamed",
        "the account kept its OS account: {listed}"
    );
    assert_eq!(accounts[0]["osUsername"], "johnd");
    let taker = Page::signed_in(gate.server.address(), "john.doe");
    let refused = taker.call(
        "open",
        Some(serde_json::json!({"kind": "host", "profileName": "plain"})),
    );
    assert_eq!(
        refused["reasonCode"], "noOsAccount",
        "an account given another's old username has no OS account: {refused}"
    );
}

/// A host session as another OS account, live (plans/archive/Terminal-Fancy2.md §4.6): on a Linux server set up for it (a
/// root-owned copy of the moqui binary that MOQUI_RUNAS_TEST_EXEC names, its sudoers line from `moqui term-exec
/// --print-setup`, and /etc/moqui/run-as.conf allowing the account MOQUI_RUNAS_TEST_ACCOUNT names), the program runs as
/// that account, with its environment and in its home, and nothing of it is left once the session is ended.
/// `scripts/test-runas-docker.sh` sets that up in a container and runs this; by hand:
/// `cargo test -p moqui-host --test it -- --ignored --exact termws::a_host_session_runs_as_another_account`.
#[test]
#[ignore = "needs a Linux server set up for run-as, MOQUI_RUNAS_TEST_ACCOUNT and MOQUI_RUNAS_TEST_EXEC"]
fn a_host_session_runs_as_another_account() {
    if !crate::common::own_process() {
        return;
    }
    let (Ok(account), Ok(exec)) = (
        std::env::var("MOQUI_RUNAS_TEST_ACCOUNT"),
        std::env::var("MOQUI_RUNAS_TEST_EXEC"),
    ) else {
        panic!(
            "MOQUI_RUNAS_TEST_ACCOUNT names the account /etc/moqui/run-as.conf allows, MOQUI_RUNAS_TEST_EXEC the \
             root-owned moqui binary the sudoers line names"
        );
    };
    let id_of = |flag: &str| {
        let out = std::process::Command::new("id")
            .args([flag, &account])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let uid: u32 = id_of("-u").parse().expect("the account exists");
    let helper = helper_property();
    let gate = crate::common::start_with_conf_files(
        "termws-runas-live",
        None,
        &format!(
            r#"<terminal run-as="person" run-as-exec="{exec}"><host-profile name="bash" title="bash" command="bash"/></terminal>"#
        ),
        &[("moqui_conf__instance__purpose", "dev"), (helper.0, &helper.1)],
        &[],
    );
    let page = Page::signed_in(gate.server.address(), "john.doe");
    gate.server.factory().flush_sessions().unwrap();
    let (_, errors) = terminal_service(
        &gate,
        "john.doe",
        "store#TerminalOsAccount",
        &[("username", "john.doe"), ("osUsername", &account)],
    );
    assert!(errors.is_empty(), "{errors}");
    let opened = page.call("open", Some(serde_json::json!({"kind": "host", "profileName": "bash"})));
    let id = opened["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("{opened}"))
        .to_string();
    let mut socket = page.attach(&id, None);
    socket
        .send(Message::Binary(
            b"echo \"as=$(id -un) user=$USER home=$HOME pwd=$(pwd) shell=$SHELL\"\r"
                .to_vec()
                .into(),
        ))
        .unwrap();
    let home = std::process::Command::new("getent")
        .args(["passwd", &account])
        .output()
        .map(|out| {
            String::from_utf8_lossy(&out.stdout)
                .split(':')
                .nth(5)
                .unwrap_or_default()
                .to_string()
        })
        .unwrap();
    read_messages_until(
        &mut socket,
        &format!("as={account} user={account} home={home} pwd={home} shell="),
    )
    .unwrap();
    // a program of its own in the background, which the end takes too: bash passes the hang-up to its jobs
    socket.send(Message::Binary(b"sleep 300 &\r".to_vec().into())).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!processes_of(uid).is_empty(), "the account's programs run");
    page.call("close", Some(serde_json::json!({"sessionId": id})));
    assert!(read_messages_until(&mut socket, "never").is_err(), "it ends when ended");
    let deadline = Instant::now() + Duration::from_secs(8);
    while !processes_of(uid).is_empty() {
        assert!(
            Instant::now() < deadline,
            "left running as {account}: {:?}",
            processes_of(uid)
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The processes running as `uid`, by /proc: their pids and names.
fn processes_of(uid: u32) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .bytes()
                .all(|byte| byte.is_ascii_digit())
        })
        .filter_map(|entry| {
            let status = std::fs::read_to_string(entry.path().join("status")).ok()?;
            let real = status
                .lines()
                .find_map(|line| line.strip_prefix("Uid:"))?
                .split_whitespace()
                .next()?
                .parse::<u32>()
                .ok()?;
            let name = status
                .lines()
                .find_map(|line| line.strip_prefix("Name:"))?
                .trim()
                .to_string();
            (real == uid).then(|| format!("{} {name}", entry.file_name().to_string_lossy()))
        })
        .collect()
}

/// The Terminal screen with the openings and actions of a thread terminal, as Agent Code's wire would call them.
const THREAD_TRANSITIONS: &str = r#"<screen-extend>
    <transition name="openThread" method="post" begin-transaction="false" authz-action="view">
        <actions><script>ec.resource.script('component://framework/service/org/moqui/terminal/TerminalWeb.js').execute('web', {verb: 'open#TerminalSession', names: ['kind', 'cols', 'rows', 'conversationId', 'clientTerminalId', 'label', 'directory', 'env']})</script></actions>
        <default-response type="none"/>
    </transition>
    <transition name="clearThread" method="post" begin-transaction="false" authz-action="view">
        <actions><script>ec.resource.script('component://framework/service/org/moqui/terminal/TerminalWeb.js').execute('web', {verb: 'clear#TerminalSession', names: ['sessionId']})</script></actions>
        <default-response type="none"/>
    </transition>
</screen-extend>
"#;

/// A test's policy for thread terminals: a conversation whose id starts with `allowed` may open one, a plain sh in a
/// scratch directory with a variable of its own.
struct TestThreadPolicy(std::path::PathBuf);

impl moqui_core::terminal::ThreadTerminalPolicy for TestThreadPolicy {
    fn plan(&self, opening: &moqui_core::terminal::ThreadOpening) -> Result<moqui_core::terminal::ThreadPlan, String> {
        if !opening.conversation_id.starts_with("allowed") {
            return Err("not this conversation".to_string());
        }
        Ok(moqui_core::terminal::ThreadPlan {
            directory: self.0.clone(),
            env: vec![("THREAD_TEST".to_string(), "from-the-policy".to_string())],
            argv: vec!["sh".to_string()],
            ..Default::default()
        })
    }
}

/// The thread kind (plans/archive/Terminal-Fancy2.md §4.7): not available with no policy; under one, opened idempotently by its
/// conversation and client id, refused where the policy says no, started again after its program ended with its
/// history first, cleared, and 1000 columns wide at most.
#[test]
fn a_thread_terminal_opens_by_its_policy_restarts_with_its_history_and_clears() {
    if !crate::common::own_process() {
        return;
    }
    let helper = helper_property();
    let gate = crate::common::start_with_conf_files(
        "termws-thread",
        None,
        "<terminal/>",
        &[("moqui_conf__instance__purpose", "dev"), (helper.0, &helper.1)],
        &[
            (
                "components/addon/term-thread/component.xml",
                r#"<component name="term-thread"/>"#,
            ),
            (
                "components/addon/term-thread/screen-extend/webroot/screen/webroot/apps/Terminal.xml",
                THREAD_TRANSITIONS,
            ),
        ],
    );
    let page = Page::signed_in(gate.server.address(), "john.doe");
    gate.server.factory().flush_sessions().unwrap();
    let opening = |conversation: &str, cols: u32| {
        page.call(
            "openThread",
            Some(
                serde_json::json!({"kind": "thread", "cols": cols, "rows": 30, "conversationId": conversation,
                "clientTerminalId": "t1", "label": "build", "env": "{\"EXTRA\":\"x\"}"}),
            ),
        )
    };
    let refused = opening("allowed-1", 100);
    assert_eq!(
        refused["reasonCode"], "notAvailable",
        "no policy, no thread kind: {refused}"
    );

    let scratch = std::env::temp_dir().join(format!("moqui-thread-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    moqui_core::terminal::register_policy(
        gate.server.factory(),
        std::sync::Arc::new(TestThreadPolicy(scratch.clone())),
    );
    let opened = opening("allowed-1", 2000);
    let id = opened["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("{opened}"))
        .to_string();
    assert_eq!(opened["session"]["kind"], "thread");
    assert_eq!(opened["session"]["cols"], 1000, "1000 columns at most");
    assert_eq!(opened["session"]["thread"]["conversationId"], "allowed-1");
    assert_eq!(
        opening("allowed-1", 100)["sessionId"],
        id.as_str(),
        "an open of a live one answers it"
    );
    assert_eq!(opening("denied-1", 100)["reasonCode"], "notAllowed");

    let mut socket = page.attach(&id, None);
    socket
        .send(Message::Binary(
            b"echo \"$THREAD_TEST thread-$((2+3)) $EXTRA\"\r".to_vec().into(),
        ))
        .unwrap();
    read_messages_until(&mut socket, "from-the-policy thread-5 x").unwrap();
    socket.send(Message::Binary(b"exit 7\r".to_vec().into())).unwrap();
    assert!(read_messages_until(&mut socket, "never")
        .unwrap_err()
        .contains("status 7"));

    // started again: the same id, its history first, and a new shell
    let mut again = page.attach_restart(&id);
    let (texts, _) = read_messages_until(&mut again, "from-the-policy thread-5 x").unwrap();
    assert!(
        texts.iter().any(|text| text.contains(r#""type":"restarted""#)),
        "{texts:?}"
    );
    again
        .send(Message::Binary(b"echo second-$((3+4))\r".to_vec().into()))
        .unwrap();
    read_messages_until(&mut again, "second-7").unwrap();

    // cleared: the windows are told, and a window that comes back gets none of what was before
    let cleared = page.call("clearThread", Some(serde_json::json!({"sessionId": id})));
    assert_eq!(cleared["session"]["id"], id.as_str(), "{cleared}");
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut told = false;
    while !told {
        assert!(Instant::now() < deadline, "the window was not told it was cleared");
        if let Ok(Message::Text(text)) = again.read() {
            told = text.contains(r#""type":"cleared""#);
        }
    }
    again
        .send(Message::Binary(b"echo after-$((4+5))\r".to_vec().into()))
        .unwrap();
    read_messages_until(&mut again, "after-9").unwrap();
    drop(again);
    let mut back = page.attach(&id, None);
    let (_, seen) = read_messages_until(&mut back, "after-9").unwrap();
    assert!(
        !String::from_utf8_lossy(&seen).contains("second-7"),
        "{}",
        String::from_utf8_lossy(&seen)
    );
    page.call("close", Some(serde_json::json!({"sessionId": id})));
    let _ = std::fs::remove_dir_all(scratch);
}

/// The holder (plans/archive/Terminal-Fancy.md §7.5): a host session's program runs on through a restart of the server,
/// and the next window gets its output again and goes on with it.
#[test]
fn a_host_session_outlives_a_restart_of_the_server() {
    if !crate::common::own_process() {
        return;
    }
    let helper = helper_property();
    let gate = crate::common::start_with_conf_properties(
        "termws-hold",
        None,
        r#"<terminal><host-profile name="plain" command="sh"/></terminal>"#,
        &[("moqui_conf__instance__purpose", "dev"), (helper.0, &helper.1)],
    );
    let page = Page::signed_in(gate.server.address(), "john.doe");
    gate.server.factory().flush_sessions().unwrap();
    let options = page.call("options", None);
    let opened = page.call(
        "open",
        Some(serde_json::json!({"kind": "host", "profileName": "plain"})),
    );
    let id = opened["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("{opened} {options}"))
        .to_string();
    let mut socket = page.attach(&id, None);
    socket
        .send(Message::Binary(
            b"marker=before-$((40+2)); echo $marker\r".to_vec().into(),
        ))
        .unwrap();
    read_messages_until(&mut socket, "before-42").unwrap();
    assert_eq!(page.call("options", None)["options"]["hostSessionsOutliveServer"], true);
    // recorded from here (plans/archive/Terminal-Fancy2.md §4.5): the holder writes it, so the restart loses nothing of it
    let recorded = page.call("rename", Some(serde_json::json!({"sessionId": id, "record": "Y"})));
    assert_eq!(recorded["session"]["recording"], true, "{recorded}");
    socket
        .send(Message::Binary(b"echo while-$((5*5))\r".to_vec().into()))
        .unwrap();
    read_messages_until(&mut socket, "while-25").unwrap();

    let gate = gate.restart();
    drop(socket);
    let page = Page::signed_in(gate.server.address(), "john.doe");
    gate.server.factory().flush_sessions().unwrap();
    let listed = page.call("sessions", None);
    assert!(
        listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|session| session["id"] == id.as_str()),
        "the session is listed again after the restart: {listed}"
    );
    let mut back = page.attach(&id, None);
    let (texts, _) = read_messages_until(&mut back, "before-42").unwrap();
    assert!(texts[0].contains(r#""reset":true"#), "{texts:?}");
    // the same shell: its variable is still set
    back.send(Message::Binary(b"echo still-$marker\r".to_vec().into()))
        .unwrap();
    read_messages_until(&mut back, "still-before-42").unwrap();
    // still recording after the restart, said so again, and the file holds what came before and after it
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let listed = page.call("sessions", None);
        let recording = listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == id.as_str() && s["recording"] == true);
        if recording {
            break;
        }
        assert!(Instant::now() < deadline, "the recording is shown again: {listed}");
        std::thread::sleep(Duration::from_millis(100));
    }
    let stopped = page.call("rename", Some(serde_json::json!({"sessionId": id, "record": "N"})));
    assert_eq!(stopped["session"]["recording"], false, "{stopped}");
    let recordings = page.call("recordings", None);
    let recording_id = recordings["recordings"][0]["recordingId"]
        .as_str()
        .unwrap_or_else(|| panic!("{recordings}"))
        .to_string();
    let cast = page.get_text(&format!("recording?recordingId={recording_id}"));
    assert!(cast.contains("while-25") && cast.contains("still-before-42"), "{cast}");
    assert!(
        cast.lines().next().unwrap_or_default().contains(r#""version":2"#),
        "{cast}"
    );
    page.call("close", Some(serde_json::json!({"sessionId": id})));
    assert!(read_messages_until(&mut back, "never").is_err());
}

/// Attention (plans/archive/Terminal-Fancy.md §11): bash with the shell integration says when a command runs and how it
/// ended, and a session that asks for its user while the page does not look at it sends a TerminalAttention
/// notification.
#[test]
fn a_session_says_its_status_and_notifies_when_nobody_looks() {
    if !crate::common::own_process() {
        return;
    }
    let helper = helper_property();
    let gate = crate::common::start_with_conf_properties(
        "termws-attention",
        None,
        r#"<terminal><host-profile name="plain" command="sh"/>
            <host-profile name="ib" command="bash" integration="true"/></terminal>"#,
        &[("moqui_conf__instance__purpose", "dev"), (helper.0, &helper.1)],
    );
    let page = Page::signed_in(gate.server.address(), "john.doe");
    gate.server.factory().flush_sessions().unwrap();
    moqui_core::notify::capture::allow();
    let capture = moqui_core::notify::capture::NotificationCapture::of(gate.server.factory());
    capture.enable().unwrap();

    // the integration is bash's only where the server gives it one: not macOS's own /bin/bash (3.2), which it leaves alone
    if integrated_bash_on_path() {
        let opened = page.call("open", Some(serde_json::json!({"kind": "host", "profileName": "ib"})));
        let id = opened["sessionId"]
            .as_str()
            .unwrap_or_else(|| panic!("{opened}"))
            .to_string();
        let mut socket = page.attach(&id, None);
        read_messages_until(&mut socket, "\x1b]133;A").unwrap();
        socket.send(Message::Binary(b"false\r".to_vec().into())).unwrap();
        let (texts, bytes) = read_messages_until(&mut socket, "\x1b]133;D;1").unwrap();
        assert!(
            String::from_utf8_lossy(&bytes).contains("\x1b]133;C"),
            "the command's start is marked"
        );
        let mut states = texts;
        while !states.iter().any(|text| text.contains(r#""status":"error""#)) {
            states.extend(read_messages_until(&mut socket, "\x1b]133;A").unwrap().0);
        }
        page.call("close", Some(serde_json::json!({"sessionId": id})));
    }

    let opened = page.call(
        "open",
        Some(serde_json::json!({"kind": "host", "profileName": "plain"})),
    );
    let id = opened["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("{opened}"))
        .to_string();
    let mut socket = page.attach(&id, None);
    socket
        .send(Message::Text(r#"{"type":"view","visible":false}"#.into()))
        .unwrap();
    socket
        .send(Message::Binary(
            b"printf '\\033]7501;state=blocked;kind=permission\\007'\r"
                .to_vec()
                .into(),
        ))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let sent = capture.messages(Some("TerminalAttention"));
        if let Some(message) = sent.first() {
            let text = moqui_lib::json::to_json(message).to_string();
            assert!(text.contains("is waiting") && text.contains(&id), "{text}");
            break;
        }
        assert!(Instant::now() < deadline, "no TerminalAttention notification");
        let _ = socket.read();
    }
    let listed = page.call("sessions", None);
    let session = listed["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["id"] == id.as_str())
        .cloned()
        .unwrap();
    assert_eq!(
        (session["status"].clone(), session["unseen"].clone()),
        (serde_json::json!("blocked"), serde_json::json!(true))
    );
    // looking at it again clears unseen
    socket
        .send(Message::Text(r#"{"type":"view","visible":true}"#.into()))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while page.call("sessions", None)["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|session| session["unseen"] == true)
    {
        assert!(Instant::now() < deadline, "still unseen");
        let _ = socket.read();
    }
}

/// Whether the first `bash` on the `PATH` is one the server integrates: any but macOS's own `/bin/bash`, as
/// `term::host` decides on the resolved program.
pub(crate) fn integrated_bash_on_path() -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path)
        .map(|dir| dir.join("bash"))
        .find(|candidate| candidate.is_file())
        .is_some_and(|bash| !(cfg!(target_os = "macos") && bash == std::path::Path::new("/bin/bash")))
}

/// The Desktop and Mobile apps' way in (plans/archive/Terminal-Fancy.md §12): the host signs requests and the socket in
/// by the device's login key, with no session to keep a sign-in in. From another machine a command line then takes a
/// ticket of confirm#TerminalUser (the password, in that one request) at its opening and at its socket's attach.
#[test]
fn a_device_key_opens_a_remote_command_line_with_a_ticket() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start_with_conf_properties(
        "termws-key",
        None,
        r#"<terminal remote="true"/>"#,
        &[
            ("moqui_conf__instance__purpose", "dev"),
            (
                "moqui_conf__webapp_list__webapp__WEBROOT__client_ip_header",
                "X-Real-IP",
            ),
        ],
    );
    let address = gate.server.address();
    let key = {
        let context = gate.server.factory().new_context();
        let _entered = context.enter();
        moqui_core::user::internal_login_user("john.doe").unwrap();
        moqui_core::user::get_login_key(None).unwrap()
    };
    // a believed proxy says the client is another machine, over HTTPS
    let remote = [("X-Real-IP", "198.51.100.20"), ("X-Forwarded-Proto", "https")];
    let call = |name: &str, body: serde_json::Value| -> serde_json::Value {
        let headers: Vec<(&str, &str)> = [("login_key", key.as_str()), ("Content-Type", "application/json")]
            .into_iter()
            .chain(remote)
            .collect();
        let (status, _, text) = crate::common::exchange(
            address,
            &crate::common::http_request("POST", &format!("/apps/Terminal/{name}"), &headers, &body.to_string()),
        );
        assert_eq!(status, 200, "{name}: {text}");
        serde_json::from_str(&text).unwrap_or_else(|err| panic!("{name}: {err}: {text}"))
    };
    let refused = call("open", serde_json::json!({"kind": "command"}));
    assert_eq!(refused["reasonCode"], "reauthRequired", "{refused}");
    let wrong = call("confirm", serde_json::json!({"password": "not it"}));
    assert!(wrong["ticket"].is_null(), "{wrong}");
    let confirmed = call("confirm", serde_json::json!({"password": "moqui"}));
    let ticket = confirmed["ticket"]
        .as_str()
        .unwrap_or_else(|| panic!("{confirmed}"))
        .to_string();
    let opened = call("open", serde_json::json!({"kind": "command", "ticket": ticket}));
    let id = opened["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("{opened}"))
        .to_string();

    let socket = |query: &str, ticket: &str| {
        let uri: tungstenite::http::Uri = format!("ws://{address}/termws?session={id}{query}").parse().unwrap();
        let mut request = ClientRequestBuilder::new(uri).with_header("login_key", key.as_str());
        for (name, value) in remote {
            request = request.with_header(name, value);
        }
        let (mut socket, response) = connect(request).unwrap();
        assert_eq!(response.status().as_u16(), 101);
        if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
            stream.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        }
        let attach = serde_json::json!({"type": "attach", "cols": 100, "rows": 30, "have": null, "ticket": ticket});
        socket.send(Message::Text(attach.to_string().into())).unwrap();
        socket
    };
    // no ticket, or one in the address, where logs would keep it: the attach asks for a recent sign-in
    for query in [String::new(), format!("&ticket={ticket}")] {
        assert_eq!(
            read_messages_until(&mut socket(&query, "none"), "never").unwrap_err(),
            "reauthRequired"
        );
    }
    // a program that drives the session shows it in a header, and the same ticket in the address is none
    let screen = |query: &str, ticket: &str| {
        let headers: Vec<(&str, &str)> = [("login_key", key.as_str()), ("x-moqui-terminal-ticket", ticket)]
            .into_iter()
            .chain(remote)
            .collect();
        let path = format!("/rest/s1/moqui/terminal/{id}/screen{query}");
        crate::common::exchange(address, &crate::common::http_request("GET", &path, &headers, "")).2
    };
    let in_address = screen(&format!("?ticket={ticket}"), "none");
    assert!(in_address.contains("Confirm it is you"), "{in_address}");
    let in_header = screen("", &ticket);
    assert!(in_header.contains("\"lines\""), "{in_header}");
    let mut attached = socket("", &ticket);
    read_messages_until(&mut attached, "moqui> ").unwrap();
}

/// System › Terminal sessions (plans/archive/Terminal-Fancy.md P9): an administrator lists every user's sessions and
/// ends another user's, which is an audit row; a plain user may do neither.
#[test]
fn an_administrator_lists_and_ends_another_users_session() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start_with_conf_properties("termws-admin", Some(PLAIN_USER), "", &[]);
    let address = gate.server.address();
    let plain = Page::signed_in(address, "plain.user");
    gate.server.factory().flush_sessions().unwrap();
    let opened = plain.call("open", Some(serde_json::json!({"kind": "apps"})));
    let id = opened["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("{opened}"))
        .to_string();

    let call = |username: &str, service: &str, parameters: &[(&str, &str)]| {
        let context = gate.server.factory().new_context();
        let _entered = context.enter();
        moqui_core::user::internal_login_user(username).unwrap();
        let parameters: std::collections::BTreeMap<String, moqui_lib::object::Value> = parameters
            .iter()
            .map(|(name, value)| (name.to_string(), moqui_lib::object::Value::string(*value)))
            .collect();
        let out = moqui_core::service::sync(&format!("org.moqui.terminal.TerminalServices.{service}"), &parameters);
        let mut errors = moqui_core::context::ExecutionContext::with_current(|ec| ec.message().errors().join("; "))
            .unwrap_or_default();
        let out = match out {
            Ok(out) => out,
            Err(err) => {
                errors.push_str(err.message());
                Default::default()
            }
        };
        (
            moqui_lib::json::to_json(&moqui_lib::object::Value::Map(out.into_iter().collect())),
            errors,
        )
    };
    let (refused, errors) = call("plain.user", "find#AllTerminalSessions", &[]);
    assert!(
        !errors.is_empty() && refused["sessions"].is_null(),
        "{refused} {errors}"
    );
    let (listed, errors) = call("john.doe", "find#AllTerminalSessions", &[]);
    let row = listed["sessions"]
        .as_array()
        .unwrap_or_else(|| panic!("{listed} {errors}"))
        .iter()
        .find(|row| row["id"] == id.as_str())
        .cloned();
    assert_eq!(
        row.map(|row| row["username"].clone()),
        Some(serde_json::json!("plain.user")),
        "{listed}"
    );
    let (_, errors) = call(
        "john.doe",
        "end#TerminalSessionOf",
        &[("sessionId", &id), ("reason", "test")],
    );
    assert!(errors.is_empty(), "{errors}");
    let audited = {
        let context = gate.server.factory().new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        gate.server
            .factory()
            .entity()
            .unwrap()
            .find("moqui.entity.EntityAuditLog")
            .unwrap()
            .eq(
                "changedEntityName",
                moqui_lib::object::Value::string("moqui.terminal.TerminalSession"),
            )
            .eq("pkPrimaryValue", moqui_lib::object::Value::string(&id))
            .count()
            .unwrap()
    };
    assert_eq!(audited, 1, "the end of another user's session is an audit row");
    let deadline = Instant::now() + Duration::from_secs(10);
    while plain.call("sessions", None)["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["id"] == id.as_str())
    {
        assert!(Instant::now() < deadline, "the session did not end");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The fake model and Assist bound to it, with the Dev AIDE's security, for a run of the dev tools' `terminal` tool.
#[cfg(feature = "devtools")]
pub(crate) const TOOL_ENDPOINT: &str = "termws-tool-fake";

/// A run of `john.doe`'s dev agent on the fake model, waited on until it pauses or ends.
#[cfg(feature = "devtools")]
pub(crate) fn tool_run(
    factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>,
    replies: Vec<moqui_llm::provider::fake::Reply>,
) -> (String, moqui_llm::run::state::RunState) {
    moqui_llm::provider::fake::script(TOOL_ENDPOINT, replies);
    let started = moqui_llm::run::start_run(
        factory,
        &moqui_llm::run::StartRequest {
            user_id: "EX_JOHN_DOE".to_string(),
            agent_id: "dev".to_string(),
            text: "Use my terminals".to_string(),
            ..Default::default()
        },
    )
    .unwrap();
    let state = moqui_llm::run::wait_for(factory, &started.run_id, Duration::from_secs(30)).unwrap();
    (started.run_id, state)
}

/// The `terminal` tool called with `parameters`, as the model's reply.
#[cfg(feature = "devtools")]
pub(crate) fn terminal_call(id: &str, parameters: serde_json::Value) -> moqui_llm::provider::fake::Reply {
    moqui_llm::provider::fake::Reply::steps(vec![
        moqui_llm::provider::fake::Step::Tool {
            id: id.to_string(),
            name: "terminal".to_string(),
            arguments: parameters.to_string(),
            pieces: 1,
        },
        moqui_llm::provider::fake::Step::Finish("tool_calls".to_string()),
    ])
}

/// What the model read back from its tool calls, for a failure's message.
#[cfg(feature = "devtools")]
pub(crate) fn tool_results() -> Vec<String> {
    moqui_llm::provider::fake::requests(TOOL_ENDPOINT)
        .last()
        .and_then(|sent| sent["messages"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter(|message| message["role"] == "tool")
        .map(|message| message["text"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// The approval a paused run waits on.
#[cfg(feature = "devtools")]
pub(crate) fn waiting_on(
    factory: &moqui_core::context::ExecutionContextFactory,
    run_id: &str,
) -> moqui_llm::approval::ApprovalView {
    let facade = factory.entity().unwrap();
    let run = moqui_llm::run::load_run(&facade, run_id).unwrap().unwrap();
    let approval_id = run.pause_ref.unwrap_or_else(|| panic!("run {run_id} waits on nothing"));
    moqui_llm::approval::load(&facade, &approval_id).unwrap().unwrap()
}

/// The approvals of a run.
#[cfg(feature = "devtools")]
fn approvals_of(factory: &moqui_core::context::ExecutionContextFactory, run_id: &str) -> usize {
    factory
        .entity()
        .unwrap()
        .find("moqui.agent.AgentApproval")
        .unwrap()
        .eq("agentRunId", moqui_lib::object::Value::string(run_id))
        .disable_authz()
        .list()
        .unwrap()
        .values()
        .len()
}

#[cfg(feature = "devtools")]
impl Page {
    /// A decision on an approval card from this page, as the drawer posts it.
    pub(crate) fn decide(&self, approval_id: &str, decision: &str) {
        self.assist(
            "decide",
            &serde_json::json!({"approvalId": approval_id, "decision": decision, "feedback": "not that one"}),
        );
    }

    /// A call of the drawer's from this page.
    fn assist(&self, call: &str, body: &serde_json::Value) {
        let (status, _, text) = crate::common::exchange(
            self.address,
            &crate::common::http_request(
                "POST",
                &format!("/assist/{call}"),
                &[
                    ("Cookie", self.cookie.as_str()),
                    ("Accept", "application/json"),
                    ("Content-Type", "application/json"),
                    ("X-CSRF-Token", self.token.as_str()),
                ],
                &body.to_string(),
            ),
        );
        assert_eq!(status, 200, "{call} {body}: {text}");
    }
}

/// A server with the Dev AIDE, its agent and tool policy, and the fake model, with a plain sh and an integrated bash.
#[cfg(feature = "devtools")]
pub(crate) fn tool_gate(name: &str) -> crate::common::Gate {
    let helper = helper_property();
    // the dev agent and its tool policy, from the component's seed
    let agent = crate::common::dev_agent_rows();
    let security = include_str!("../../../../runtime/components/dev/dev-aide/data/DevAideSecurityData.xml").replace(
        "</entity-facade-xml>",
        &format!(
            r#"{agent}    <moqui.llm.LlmEndpoint llmEndpointId="{TOOL_ENDPOINT}" protocol="fake" description="Terminal tool fake" isLocal="Y"/>
    <moqui.llm.LlmModel modelId="{TOOL_ENDPOINT}" llmEndpointId="{TOOL_ENDPOINT}" providerModel="fake-1" tier="fast" contextWindow="32768"/>
    <moqui.llm.LlmFeatureBinding featureId="assist" modelId="{TOOL_ENDPOINT}" reasoningLevel="none"/>
</entity-facade-xml>"#
        ),
    );
    let dev_aide = std::fs::canonicalize(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/dev/dev-aide"
    ))
    .unwrap();
    crate::common::start_with_conf_files_and_links(
        name,
        Some(&security),
        r#"<terminal><host-profile name="plain" title="Plain sh" command="sh"/>
            <host-profile name="ib" command="bash" integration="true"/></terminal>"#,
        &[
            ("moqui_conf__instance__purpose", "dev"),
            ("moqui_conf__llm_facade__auto_approve__enabled", "true"),
            (helper.0, &helper.1),
        ],
        &[],
        &[(dev_aide.to_str().unwrap(), "components/dev/dev-aide")],
    )
}

/// In Auto-approve a session's first read is judged and covers its later reads, and each line typed is judged by itself:
/// one let through covers no other, keys that only move need no judging, and a push asks whatever was approved.
#[cfg(feature = "devtools")]
fn each_line_is_judged_in_auto(factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>, session: &str) {
    use serde_json::json;
    // with no model bound to judge, the agent's own does: its replies are the same script's
    let judged = |decision: &str| {
        let answer =
            json!({"effect": "e", "rule": "none", "consent": "implied", "decision": decision, "reason": "So."});
        moqui_llm::provider::fake::Reply::text(&answer.to_string())
    };
    let send = |id: &str, text: &str, keys: &str| {
        terminal_call(
            id,
            json!({"action": "send", "sessionId": session, "text": text, "keys": keys}),
        )
    };
    moqui_llm::provider::fake::clear(TOOL_ENDPOINT);
    moqui_llm::provider::fake::script(
        TOOL_ENDPOINT,
        vec![
            terminal_call("a1", json!({"action": "read", "sessionId": session})),
            judged("approve"),
            terminal_call("a2", json!({"action": "read", "sessionId": session})),
            send("a3", "echo first", "Enter"),
            judged("approve"),
            send("a4", "echo second", "Enter"),
            judged("deny"),
            send("a5", "", "Up"),
            send("a6", "git pu", ""),
            judged("approve"),
            send("a7", "sh origin", "Enter"),
        ],
    );
    let started = moqui_llm::run::start_run(
        factory,
        &moqui_llm::run::StartRequest {
            user_id: "EX_JOHN_DOE".to_string(),
            agent_id: "dev".to_string(),
            text: "Echo it in my terminal".to_string(),
            mode: Some(moqui_llm::approval::mode::Mode::Auto),
            said: Some(json!(true)),
            ..Default::default()
        },
    )
    .unwrap();
    let state = moqui_llm::run::wait_for(factory, &started.run_id, Duration::from_secs(30)).unwrap();
    let results = tool_results();
    assert_eq!(state, moqui_llm::run::RunState::InputRequired, "{results:?}");
    assert_eq!(results.len(), 6, "{results:?}");
    for (at, denied) in [false, false, false, true, false, false].into_iter().enumerate() {
        assert_eq!(results[at].contains("auto_denied"), denied, "{at}: {results:?}");
    }
    // the push, typed in two pieces: nothing was judged for it, and its own card waits
    let card = waiting_on(factory, &started.run_id);
    assert_eq!(card.target_name, format!("terminal-type:{session}"));
    assert_eq!(card.verdict.unwrap()["rule"], "always asks");
    assert_eq!(approvals_of(factory, &started.run_id), 6, "each but the second read");
    a_line_is_judged_with_the_worktrees_files(factory, session);
}

/// A line typed by a conversation that has a worktree may run what is in it, so its judge is told which files nobody judged,
/// those that steer a build apart.
#[cfg(feature = "devtools")]
fn a_line_is_judged_with_the_worktrees_files(
    factory: &std::sync::Arc<moqui_core::context::ExecutionContextFactory>,
    session: &str,
) {
    use moqui_lib::object::Value;
    use moqui_llm::provider::fake::{self, Reply};
    use serde_json::json;
    let runtime = std::fs::canonicalize(factory.runtime_dir()).unwrap();
    let (main, worktree) = (runtime.join("judged-main"), runtime.join("worktrees/judged"));
    let git = |dir: &std::path::Path, args: &[&str]| {
        let done = std::process::Command::new("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(dir)
            .status();
        assert!(done.unwrap().success(), "git {args:?}");
    };
    std::fs::create_dir_all(&main).unwrap();
    std::fs::create_dir_all(runtime.join("worktrees")).unwrap();
    std::fs::write(main.join("a.rs"), "a").unwrap();
    git(&main, &["init", "-q"]);
    git(&main, &["add", "."]);
    git(&main, &["commit", "-q", "-m", "Start"]);
    git(
        &main,
        &["worktree", "add", "-q", "-b", "own", worktree.to_str().unwrap()],
    );
    std::fs::write(worktree.join("a.rs"), "changed").unwrap();
    std::fs::write(worktree.join("build.rs"), "fn main() {}").unwrap();

    let say = |conversation: Option<String>, replies: Vec<Reply>| {
        fake::clear(TOOL_ENDPOINT);
        fake::script(TOOL_ENDPOINT, replies);
        let request = moqui_llm::run::StartRequest {
            user_id: "EX_JOHN_DOE".to_string(),
            agent_id: "dev".to_string(),
            conversation_id: conversation,
            text: "Check that it builds".to_string(),
            mode: Some(moqui_llm::approval::mode::Mode::Auto),
            said: Some(json!(true)),
            ..Default::default()
        };
        let started = moqui_llm::run::start_run(factory, &request).unwrap();
        moqui_llm::run::wait_for(factory, &started.run_id, Duration::from_secs(30)).unwrap();
        started.run_id
    };
    let facade = factory.entity().unwrap();
    let first = say(None, vec![Reply::text("Hello.")]);
    let conversation = moqui_llm::run::load_run(&facade, &first)
        .unwrap()
        .unwrap()
        .conversation_id;
    let root = |id: &str, fields: &[(&str, &str)]| {
        let mut row = facade.make_value("moqui.dev.DevAideRoot").unwrap();
        row.set("rootId", Value::string(id));
        for (field, value) in fields {
            row.set(*field, Value::string(*value));
        }
        moqui_core::context::ExecutionContext::with_current(|ec| {
            let _authz = ec.disable_authz();
            row.create(&facade).unwrap();
        });
    };
    let main = main.display().to_string();
    root("JUDGED", &[("location", &main), ("label", "judged")]);
    let worktree = worktree.display().to_string();
    let own = [
        ("location", worktree.as_str()),
        ("worktreeOf", &main),
        ("conversationId", &conversation),
        ("worktreeUserId", "EX_JOHN_DOE"),
    ];
    root("JUDGED_WT", &own);
    let line = json!({"action": "send", "sessionId": session, "text": "cargo check", "keys": "Enter"});
    say(
        Some(conversation.clone()),
        vec![terminal_call("w1", line.clone()), Reply::text("no answer, so it asks")],
    );
    let asked = fake::requests(TOOL_ENDPOINT).pop().unwrap();
    assert!(asked["system"]
        .as_str()
        .unwrap()
        .contains("nobody has judged those files"));
    let act = asked["messages"][0]["text"].as_str().unwrap();
    for told in [
        r#""decideSecurityOrRunHere":["build.rs"]"#,
        r#""changedFiles":["a.rs","build.rs"]"#,
    ] {
        assert!(act.contains(told), "{told}: {act}");
    }
    // what cannot be read is said, and is no worktree with nothing changed
    std::fs::remove_dir_all(&worktree).unwrap();
    say(
        Some(conversation),
        vec![terminal_call("w2", line), Reply::text("no answer, so it asks")],
    );
    let asked = fake::requests(TOOL_ENDPOINT).pop().unwrap();
    let act = asked["messages"][0]["text"].as_str().unwrap();
    assert!(act.contains("nobody judged could not be read"), "{act}");
}

/// The dev tools' `terminal` tool (plans/archive/Terminal-Fancy2.md §4.3, D4): a run's first read of a session asks once, with
/// a card that names the session; approved, the run types and waits there with no other card; another session asks
/// again, and refused it is not read; ending a session asks though it was approved; and a new run asks again.
#[cfg(feature = "devtools")]
#[test]
fn the_terminal_tool_asks_once_per_session_in_a_run() {
    use moqui_llm::run::state::RunState;
    use serde_json::json;
    if !crate::common::in_checkout() || !crate::common::own_process() {
        return;
    }
    let gate = tool_gate("termws-tool");
    let factory = std::sync::Arc::clone(gate.server.factory());
    let page = Page::signed_in(gate.server.address(), "john.doe");
    factory.flush_sessions().unwrap();
    let open = |profile: &str| {
        let opened = page.call(
            "open",
            Some(json!({"kind": "host", "profileName": profile, "cols": 80, "rows": 24})),
        );
        opened["sessionId"]
            .as_str()
            .unwrap_or_else(|| panic!("{opened}"))
            .to_string()
    };
    let (first, second) = (open("plain"), open("plain"));
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_llm::provider::fake::clear(TOOL_ENDPOINT);

    let (run_id, state) = tool_run(
        &factory,
        vec![
            terminal_call("t1", json!({"action": "read", "sessionId": first})),
            terminal_call(
                "t2",
                json!({"action": "send", "sessionId": first, "text": "echo tool-$((6+7))", "keys": "Enter"}),
            ),
            terminal_call(
                "t3",
                json!({"action": "wait", "sessionId": first, "pattern": "^tool-13$", "timeoutSeconds": 10}),
            ),
            terminal_call("t4", json!({"action": "read", "sessionId": second})),
            terminal_call("t5", json!({"action": "end", "sessionId": first})),
            moqui_llm::provider::fake::Reply::text("Done."),
        ],
    );
    assert_eq!(
        state,
        RunState::InputRequired,
        "the first read asks: {:?}",
        tool_results()
    );
    let card = waiting_on(&factory, &run_id);
    assert_eq!(card.target_name, format!("terminal:{first}"));
    assert_eq!(card.classification, moqui_llm::tools::Classification::External);
    assert_eq!(card.args["sessionId"], first.as_str());
    page.decide(&card.approval_id, "approve");

    // the read, the keys and the wait ran on that one approval; the other session's read asks
    assert_eq!(
        moqui_llm::run::wait_for(&factory, &run_id, Duration::from_secs(30)).unwrap(),
        RunState::InputRequired
    );
    let card = waiting_on(&factory, &run_id);
    assert_eq!(card.target_name, format!("terminal:{second}"), "another session asks");
    assert_eq!(
        approvals_of(&factory, &run_id),
        2,
        "one approval for the first session's read, keys and wait"
    );
    let (screen, errors) = terminal_service(
        &gate,
        "john.doe",
        "get#TerminalScreen",
        &[("sessionId", &first), ("scope", "last"), ("lines", "5")],
    );
    assert!(errors.is_empty(), "{errors}");
    assert!(screen.to_string().contains("tool-13"), "the keys were typed: {screen}");
    let refused_id = card.approval_id.clone();
    page.decide(&refused_id, "reject");

    // ending the approved session asks again, as a destructive call
    assert_eq!(
        moqui_llm::run::wait_for(&factory, &run_id, Duration::from_secs(30)).unwrap(),
        RunState::InputRequired,
        "{:?}",
        tool_results()
    );
    let card = waiting_on(&factory, &run_id);
    assert_eq!(card.target_name, format!("terminal-end:{first}"));
    assert_eq!(card.classification, moqui_llm::tools::Classification::Destructive);
    page.decide(&card.approval_id, "approve");
    assert_eq!(
        moqui_llm::run::wait_for(&factory, &run_id, Duration::from_secs(30)).unwrap(),
        RunState::Completed
    );
    let (ended, _) = terminal_service(&gate, "john.doe", "get#TerminalScreen", &[("sessionId", &first)]);
    assert_ne!(ended["status"], "running", "the end ran: {ended}");
    let refused = moqui_llm::approval::load(&factory.entity().unwrap(), &refused_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        refused.status,
        moqui_llm::approval::ApprovalStatus::Rejected,
        "the refused read never ran"
    );

    // a new run asks again for a session another run was let into
    let (next_run, state) = tool_run(
        &factory,
        vec![
            terminal_call("n1", json!({"action": "read", "sessionId": second})),
            terminal_call(
                "n2",
                json!({"action": "send", "sessionId": second, "text": "echo typed-$((6+7))"}),
            ),
            terminal_call("n3", json!({"action": "end", "sessionId": second})),
            terminal_call("n4", json!({"action": "open", "profileName": "plain"})),
            terminal_call("n5", json!({"action": "read", "sessionId": second})),
            moqui_llm::provider::fake::Reply::text("Read it."),
        ],
    );
    assert_eq!(state, RunState::InputRequired, "a new run asks again");
    assert_eq!(
        waiting_on(&factory, &next_run).target_name,
        format!("terminal:{second}")
    );

    // Plan turned on meanwhile: the card that waited is still the user's to approve, then the approved session is only
    // read, with no typing, end or open though its approval covered typing
    let conversation_id = moqui_llm::run::load_run(&factory.entity().unwrap(), &next_run)
        .unwrap()
        .unwrap()
        .conversation_id;
    page.assist("mode", &json!({"conversationId": conversation_id, "mode": "plan"}));
    page.decide(&waiting_on(&factory, &next_run).approval_id, "approve");
    assert_eq!(
        moqui_llm::run::wait_for(&factory, &next_run, Duration::from_secs(30)).unwrap(),
        RunState::Completed
    );
    let results = tool_results();
    assert_eq!(results.len(), 5, "{results:?}");
    for (at, refused) in [(0, false), (1, true), (2, true), (3, true), (4, false)] {
        assert_eq!(results[at].contains("plan_mode"), refused, "{at}: {results:?}");
    }
    assert!(!results[4].contains("typed-13"), "{results:?}");
    assert_eq!(approvals_of(&factory, &next_run), 1, "nothing more was asked");
    // begun in Plan, a first read asks for reading alone
    moqui_llm::provider::fake::script(
        TOOL_ENDPOINT,
        vec![terminal_call("p1", json!({"action": "read", "sessionId": second}))],
    );
    let planned = moqui_llm::run::start_run(
        &factory,
        &moqui_llm::run::StartRequest {
            user_id: "EX_JOHN_DOE".to_string(),
            agent_id: "dev".to_string(),
            text: "Look at my terminal".to_string(),
            mode: Some(moqui_llm::approval::mode::Mode::Plan),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        moqui_llm::run::wait_for(&factory, &planned.run_id, Duration::from_secs(30)).unwrap(),
        RunState::InputRequired
    );
    assert_eq!(
        waiting_on(&factory, &planned.run_id).target_name,
        format!("terminal-read:{second}")
    );
    each_line_is_judged_in_auto(&factory, &second);
    page.call("close", Some(json!({"sessionId": second})));

    // a command in one call: its status and its output, waited on past the first slice of the wait
    if integrated_bash_on_path() {
        let marked = open("ib");
        // the run above waits on, and its reply with it
        moqui_llm::provider::fake::clear(TOOL_ENDPOINT);
        let (run_id, state) = tool_run(
            &factory,
            vec![
                terminal_call(
                    "r1",
                    json!({"action": "run", "sessionId": marked, "text": "sleep 2; (echo late-$((2+3)); exit 5)"}),
                ),
                // what does not end by itself is left running, and the run goes on
                terminal_call(
                    "r2",
                    json!({"action": "run", "sessionId": marked, "text": "echo up; sleep 60", "timeoutSeconds": 1, "leaveRunning": true}),
                ),
                moqui_llm::provider::fake::Reply::text("It failed."),
            ],
        );
        assert_eq!(state, RunState::InputRequired, "the first use asks");
        page.decide(&waiting_on(&factory, &run_id).approval_id, "approve");
        assert_eq!(
            moqui_llm::run::wait_for(&factory, &run_id, Duration::from_secs(30)).unwrap(),
            RunState::Completed
        );
        let results = tool_results();
        let (said, left) = (results[0].as_str(), results[1].as_str());
        assert!(left.contains("still running") && left.contains(">up<"), "{results:?}");
        assert!(
            said.contains("exit status 5") && said.contains(">late-5<"),
            "{results:?}"
        );
        page.call("close", Some(json!({"sessionId": marked})));
    }
}
