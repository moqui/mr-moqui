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

//! WebSocket of a client spec (plans/archive/ClientTestHarness.md 5.4), over tungstenite as `moqui tui --server` has it. The
//! session's cookies go in the handshake. A refused handshake is an answer, not an error: the security proofs check
//! the refusals.
//!
//! In a load (plans/archive/LoadRunner.md L7) the handshake, a send given a `name`, and each receive are samples of kind `ws`
//! ([`observe`]): a refused handshake, a receive that times out and a socket that closes are errors there unless the
//! call's `expect` names their outcome (the status, `timeout`, `closed`).

use std::borrow::Cow;
use std::net::TcpStream;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::http::{Server, Session};
use super::raw::Duplex;

/// An open socket.
pub(crate) struct Socket {
    socket: tungstenite::WebSocket<Box<dyn Duplex>>,
    /// The TCP stream under it, for the read timeout of `receive`.
    tcp: TcpStream,
    closed: bool,
}

/// What `ws.connect` answers, and the socket when the handshake was accepted.
pub(crate) struct Connected {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) socket: Option<Socket>,
}

impl Connected {
    pub(crate) fn to_json(&self, id: Option<u64>) -> Value {
        let mut headers = serde_json::Map::new();
        for (name, value) in &self.headers {
            let name = name.to_ascii_lowercase();
            let joined = match headers.get(&name).and_then(Value::as_str) {
                Some(before) => format!("{before}, {value}"),
                None => value.clone(),
            };
            headers.insert(name, Value::String(joined));
        }
        json!({ "id": id, "status": self.status, "open": self.socket.is_some(), "headers": headers })
    }
}

/// The handshake for `path` on the server, with the session's cookies, the headers and the `Origin` given.
pub(crate) fn connect(
    server: &Server,
    session: &Session,
    path: &str,
    headers: &[(String, String)],
    origin: Option<&str>,
    dial: super::raw::Dial,
) -> Result<Connected, String> {
    let http_url = server.join(path);
    let ws_url = if let Some(rest) = http_url.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = http_url.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        http_url.clone()
    };
    let uri: tungstenite::http::Uri = ws_url.parse().map_err(|err| format!("{ws_url}: {err}"))?;
    let mut request = tungstenite::ClientRequestBuilder::new(uri);
    let given = |name: &str| headers.iter().any(|(key, _)| key.eq_ignore_ascii_case(name));
    for (name, value) in &session.headers {
        if !given(name) {
            request = request.with_header(name.clone(), value.clone());
        }
    }
    for (name, value) in headers {
        request = request.with_header(name.clone(), value.clone());
    }
    if let Some(origin) = origin {
        request = request.with_header("Origin", origin);
    }
    if !given("cookie") {
        if let Some(cookie) = session.cookie_header(&http_url) {
            request = request.with_header("Cookie", cookie);
        }
    }
    // a full URL's own server, which may be another one than the run's (the plain-HTTP address of an HTTPS server)
    let named = if http_url == path {
        Some(Server::parse(path, true).map_err(|err| err.to_string())?)
    } else {
        None
    };
    let (stream, tcp) = super::raw::connect(named.as_ref().unwrap_or(server), dial)?;
    match tungstenite::client(request, stream) {
        Ok((socket, response)) => Ok(Connected {
            status: response.status().as_u16(),
            headers: header_list(response.headers()),
            socket: Some(Socket {
                socket,
                tcp,
                closed: false,
            }),
        }),
        Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(response))) => Ok(Connected {
            status: response.status().as_u16(),
            headers: header_list(response.headers()),
            socket: None,
        }),
        Err(err) => Err(format!("{ws_url}: {err}")),
    }
}

/// Count one `ws` operation of a load user's scenario ([`super::load::observe_outcome`]).
pub(crate) fn observe(
    name: impl FnOnce() -> String,
    outcome: Cow<'static, str>,
    failure: Option<String>,
    elapsed: Duration,
    expect: &[String],
) -> Result<(), String> {
    super::load::observe_outcome(name, super::load::Kind::Ws, outcome, failure, elapsed, expect)
}

/// Count a handshake: its status is the outcome, and anything but 101 is an error unless `expect` lists it.
pub(crate) fn observe_connect(
    name: impl FnOnce() -> String,
    connected: &Result<Connected, String>,
    elapsed: Duration,
    expect: &[String],
) -> Result<(), String> {
    match connected {
        Ok(connected) => {
            let failure = connected
                .socket
                .is_none()
                .then(|| format!("HTTP {}: the handshake was refused", connected.status));
            observe(name, Cow::Owned(connected.status.to_string()), failure, elapsed, expect)
        }
        Err(err) => observe(name, Cow::Borrowed("error"), Some(err.clone()), elapsed, &[]),
    }
}

/// What a receive of a load user got.
enum Received {
    Frame(String),
    Timeout,
    Closed,
}

/// A receive of a load user, waiting at most `timeout` in short waits so that a stop now ends it
/// ([`super::load::check_stopped`]), counted as a sample: `ok`, `timeout` or `closed`, `error` for a broken socket.
pub(crate) fn receive_observed(
    socket: &mut Socket,
    timeout: Duration,
    name: impl FnOnce() -> String,
    expect: &[String],
) -> Result<Option<String>, String> {
    /// The longest one wait of a load user's receive: a stop now waits no longer than this.
    const SLICE: Duration = Duration::from_millis(250);
    super::load::check_stopped()?;
    let started = Instant::now();
    let deadline = started + timeout;
    let received = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match socket.receive(left.min(SLICE)) {
            Ok(Some(frame)) => break Ok(Received::Frame(frame)),
            Ok(None) if socket.closed => break Ok(Received::Closed),
            Ok(None) if Instant::now() >= deadline => break Ok(Received::Timeout),
            Ok(None) => super::load::check_stopped()?,
            Err(err) => break Err(err),
        }
    };
    let elapsed = started.elapsed();
    match received {
        Ok(Received::Frame(frame)) => {
            observe(name, Cow::Borrowed("ok"), None, elapsed, expect)?;
            Ok(Some(frame))
        }
        Ok(Received::Timeout) => {
            let failure = format!("no frame within {:.1} s", timeout.as_secs_f64());
            observe(name, Cow::Borrowed("timeout"), Some(failure), elapsed, expect)?;
            Ok(None)
        }
        Ok(Received::Closed) => {
            observe(
                name,
                Cow::Borrowed("closed"),
                Some("the socket closed".to_string()),
                elapsed,
                expect,
            )?;
            Ok(None)
        }
        Err(err) => {
            observe(name, Cow::Borrowed("error"), Some(err.clone()), elapsed, &[])?;
            Err(err)
        }
    }
}

fn header_list(headers: &tungstenite::http::HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(name, value)| (name.to_string(), String::from_utf8_lossy(value.as_bytes()).to_string()))
        .collect()
}

impl Socket {
    pub(crate) fn send(&mut self, text: &str) -> Result<(), String> {
        if self.closed {
            return Err("the socket is closed".to_string());
        }
        self.socket
            .send(tungstenite::Message::Text(text.into()))
            .map_err(|err| format!("ws send: {err}"))
    }

    /// The next text frame (a binary one as text), or none on timeout or close.
    pub(crate) fn receive(&mut self, timeout: Duration) -> Result<Option<String>, String> {
        if self.closed {
            return Ok(None);
        }
        self.tcp
            .set_read_timeout(Some(timeout.max(Duration::from_millis(1))))
            .map_err(|err| err.to_string())?;
        loop {
            match self.socket.read() {
                Ok(tungstenite::Message::Text(text)) => return Ok(Some(text.as_str().to_string())),
                Ok(tungstenite::Message::Binary(bytes)) => {
                    return Ok(Some(String::from_utf8_lossy(&bytes).to_string()))
                }
                Ok(tungstenite::Message::Close(_)) => {
                    self.closed = true;
                    return Ok(None);
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(err))
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return Ok(None)
                }
                Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                    self.closed = true;
                    return Ok(None);
                }
                Err(err) => {
                    self.closed = true;
                    return Err(format!("ws receive: {err}"));
                }
            }
        }
    }

    pub(crate) fn close(&mut self) {
        if !self.closed {
            self.closed = true;
            let _ = self.tcp.set_read_timeout(Some(Duration::from_millis(500)));
            let _ = self.socket.close(None);
            let _ = self.socket.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    /// A server that answers one connection with `status` and says that it was asked.
    fn answering(status: &'static str) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut asked = [0; 2048];
            let _ = stream.read(&mut asked).unwrap();
            write!(stream, "HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n").unwrap();
        });
        (url, thread)
    }

    #[test]
    fn a_full_url_connects_to_its_own_server_and_a_path_to_the_runs() {
        let session = Session::default();
        let status = |server: &Server, path: &str| {
            let dial = crate::test_client::raw::Dial {
                insecure: false,
                in_server: false,
                timeout: Duration::from_secs(5),
            };
            connect(server, &session, path, &[], None, dial).unwrap().status
        };
        let (own, own_thread) = answering("401 Unauthorized");
        let (other, other_thread) = answering("404 Not Found");
        let server = Server::parse(&own, true).unwrap();
        assert_eq!(status(&server, &format!("{other}/notws")), 404);
        assert_eq!(status(&server, "/notws"), 401);
        own_thread.join().unwrap();
        other_thread.join().unwrap();
    }
}
