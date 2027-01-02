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

//! The terminal's own socket (docs/ui/Terminal.md "Driving a session"): a Unix socket under the runtime's `tmp` by which
//! `moqui term`, run inside a host session, reaches the server of that session when it listens on no port, as the
//! desktop app's node does not by default. Its path is in the session's environment ([`super::token::SOCKET_ENV`]) and is the same
//! after a restart of the server and a change of its listeners, where an address may not be.
//!
//! It is no second way into the web app. It takes a connection of the server's own OS user alone (`0600`, in a `0700`
//! directory, and the peer's credentials), a request below [`RESOURCE`] alone, and only with a session's id and token,
//! which the terminal's services check ([`super::drive`]). Of the request's headers only [`KEPT`] go on, so no cookie, login
//! key or forwarding header does, and it is served as a request from a loopback peer, never as one in process, whose
//! caller is trusted with more ([`super::access::Facts::place`]).
//!
//! The socket is made when the first host session is opened, and at the start of a server whose runtime has one left
//! from an earlier start, for the sessions held since ([`super::hold`]). The file is left at a stop: nobody answers it,
//! and the next start takes its place.

use std::convert::Infallible;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::response::Response;
use http::header::{self, HeaderName, HeaderValue};
use hyper_util::rt::TokioIo;
use moqui_core::context::ExecutionContextFactory;
use moqui_lib::sync::lock;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::hold;
use super::token::{SESSION_HEADER, TOKEN_HEADER};
use crate::http::{http1_builder, serve_request, Peer, WebApp};
use crate::in_process::{InProcess, Live};

/// The REST resource of the terminal, all the socket serves.
pub(crate) const RESOURCE: &str = "/rest/s1/moqui/terminal";
/// The request headers that go on, with the session's id and token.
const KEPT: [HeaderName; 4] = [
    header::ACCEPT,
    header::CONTENT_TYPE,
    header::CONTENT_LENGTH,
    header::USER_AGENT,
];
/// The connections served at once; more wait to be taken.
const CONNECTIONS: usize = 32;
/// How long a connection has to finish its request once the server stops.
const STOP_WAIT: Duration = Duration::from_secs(5);

/// The socket of a factory's server: an extension of the factory. It holds the web app as the host in process does, so
/// not past the server's stop.
pub(crate) struct TermSocket {
    path: PathBuf,
    web: InProcess,
    /// The task that takes the connections, once the socket is made.
    taking: Mutex<Option<tokio::task::AbortHandle>>,
}

/// Give `factory`'s server its socket, to be made when a session needs it, or now when one of an earlier start may.
pub(crate) fn install(factory: &ExecutionContextFactory, web: &InProcess) {
    let socket = factory.extension(|factory| TermSocket {
        path: socket_path(factory.runtime_dir()),
        web: web.clone(),
        taking: Mutex::new(None),
    });
    if socket.path.exists() {
        socket.ensure();
    }
}

/// The path of `factory`'s socket, made when it is not there; none when it cannot be, or the server serves no web app.
pub(crate) fn path(factory: &ExecutionContextFactory) -> Option<PathBuf> {
    let socket = factory.extension_if_present::<TermSocket>()?;
    socket.ensure().then(|| socket.path.clone())
}

/// The socket's path under `runtime`, absolute: a session's program runs in a directory of its own.
fn socket_path(runtime: &Path) -> PathBuf {
    let path = runtime.join("tmp").join("term-drive").join("drive.sock");
    std::path::absolute(&path).unwrap_or(path)
}

impl TermSocket {
    /// Whether the socket is there and this server's, made when it is not.
    fn ensure(&self) -> bool {
        let mut taking = lock(&self.taking);
        if taking.as_ref().is_some_and(|task| !task.is_finished()) && self.path.exists() {
            return true;
        }
        match self.listen() {
            Ok(task) => {
                // one whose file somebody removed is reached by nobody
                if let Some(before) = taking.replace(task) {
                    before.abort();
                }
                true
            }
            Err(err) => {
                tracing::warn!(
                    "The terminal's socket {} could not be made, so moqui term in a session needs a web listener: {err}",
                    self.path.display()
                );
                false
            }
        }
    }

    fn listen(&self) -> io::Result<tokio::task::AbortHandle> {
        use std::os::unix::fs::PermissionsExt;
        let live = self.web.live().map_err(|err| io::Error::other(err.to_string()))?;
        if let Some(dir) = self.path.parent() {
            hold::make_dir(dir)?;
        }
        // another server on this runtime answers it; a file nobody answers is left from one that is gone
        if std::os::unix::net::UnixStream::connect(&self.path).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "another server on this runtime has it",
            ));
        }
        match std::fs::remove_file(&self.path) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
            _ => {}
        }
        // the listener registers with the server's Tokio runtime, and this may be a request worker's thread
        let handle = live.handle.clone();
        let _entered = handle.enter();
        let listener = UnixListener::bind(&self.path)?;
        std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600))?;
        Ok(handle.spawn(take(listener, live)).abort_handle())
    }
}

/// Take connections until the server stops.
async fn take(listener: UnixListener, live: Live) {
    let permits = Arc::new(Semaphore::new(CONNECTIONS));
    let mut closing = live.closing.clone();
    loop {
        let Ok(permit) = Arc::clone(&permits).acquire_owned().await else {
            return;
        };
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    if hold::peer_is_own_user(&stream) {
                        tokio::spawn(connection(stream, live.clone(), permit));
                    }
                }
                Err(err) => {
                    tracing::warn!("The terminal's socket took no connection: {err}");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            },
            _ = closing.changed() => return,
        }
    }
}

async fn connection(stream: UnixStream, live: Live, _permit: OwnedSemaphorePermit) {
    let Live { web, mut closing, .. } = live;
    let builder = http1_builder(&web.limits);
    let service = hyper::service::service_fn(move |request| answer(&web, request));
    let mut connection = std::pin::pin!(builder.serve_connection(TokioIo::new(stream), service));
    tokio::select! {
        result = connection.as_mut() => {
            if let Err(err) = result {
                tracing::trace!("a connection of the terminal's socket ended: {err}");
            }
        }
        _ = closing.changed() => {
            connection.as_mut().graceful_shutdown();
            let _ = tokio::time::timeout(STOP_WAIT, connection).await;
        }
    }
}

/// The answer to `request`: the web app's, or a refusal of what the socket does not serve.
fn answer<B>(
    web: &WebApp,
    request: http::Request<B>,
) -> impl std::future::Future<Output = Result<Response, Infallible>> + Send + 'static
where
    B: hyper::body::Body<Data = axum::body::Bytes> + Send + 'static,
    B::Error: Into<axum::BoxError>,
{
    let answered = admitted(request).map(|request| serve_request(web, request, &peer()));
    async move {
        match answered {
            Some(answered) => answered.await,
            None => {
                let mut refused = Response::new(axum::body::Body::from(
                    r#"{"errorCode":403,"errors":"This socket serves a terminal session's own requests only"}"#,
                ));
                *refused.status_mut() = http::StatusCode::FORBIDDEN;
                refused
                    .headers_mut()
                    .insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
                Ok(refused)
            }
        }
    }
}

/// `request` as it goes on: its method, path, query and body, and of its headers [`KEPT`] and the session's id and token.
/// None for a path that is not the terminal's, or without an id and a token.
fn admitted<B>(request: http::Request<B>) -> Option<http::Request<B>> {
    let (parts, body) = request.into_parts();
    if !is_terminal_path(parts.uri.path()) {
        return None;
    }
    // the path and query alone: a request line may name a host, which would stand for the Host header
    let mut admitted = http::Request::builder()
        .method(parts.method)
        .uri(parts.uri.path_and_query()?.clone())
        .header(header::HOST, "localhost");
    for name in [SESSION_HEADER, TOKEN_HEADER] {
        let value = parts.headers.get(name).filter(|value| !value.is_empty())?;
        admitted = admitted.header(name, value);
    }
    for name in &KEPT {
        if let Some(value) = parts.headers.get(name) {
            admitted = admitted.header(name, value);
        }
    }
    admitted.body(body).ok()
}

/// Whether `path` is the terminal's resource or below it, written plainly: names of letters, digits, `-` and `_`, so no
/// `..` and nothing encoded that a later reader of the path could take for another.
fn is_terminal_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix(RESOURCE) else {
        return false;
    };
    rest.is_empty()
        || rest.strip_prefix('/').is_some_and(|names| {
            names.split('/').all(|name| {
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            })
        })
}

/// The peer of a request: a loopback connection to a listener, as one to the server's web address is, and not in process.
/// It counts as https, since nothing of it crosses a network, so a server that serves https only answers it.
fn peer() -> Peer {
    let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
    Peer {
        remote: SocketAddr::new(loopback, 0),
        client: loopback,
        secure: false,
        https: true,
        exporter: None,
        via: moqui_core::web::RequestVia::Direct,
        listener: None,
    }
}

#[cfg(test)]
#[path = "socket_tests.rs"]
mod tests;
