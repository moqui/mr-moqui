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

//! The A2A server's routes (`moqui_llm::a2a`, docs/ai/A2A.md): `/a2a` (JSON-RPC), `/a2a/{*rest}` (HTTP+JSON) and
//! the public card at `/.well-known/agent-card.json`. The body is read whole (at most 4 MiB) and the request is served
//! on a request worker, which authenticates it and answers, or hands back what takes longer: a blocking send's wait
//! and a stream each run on a thread of their own (at most 256 at once on a node; one more is 503), so neither holds a
//! request worker; one user has at most 16 open (one more is 429). A stream is written into the response body as the
//! drawer's is. Credentials count as taken over TLS, a believed proxy's https or loopback; a refused login counts for
//! web protection. A page in a browser calls `/a2a` only from an origin `llm-facade/a2a@allow-origins` lists (CORS,
//! plans/archive/LLM-A2A-Assist2.md AS9): its preflight is answered here and its responses carry the origin, never
//! `Access-Control-Allow-Credentials` (it signs in with its own header, not a cookie); the public card allows any origin.

// hemp: framework:interface/AgentToAgent
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method};
use axum::response::Response;
use bytes::Bytes;
use moqui_lib::sync::lock;
use moqui_llm::a2a::{self, Answer, HttpRequest, Origin, Reply};
use tokio::sync::mpsc;

use crate::channel_body::{ChannelBody, Chunk};
use crate::guard::Event;
use crate::http::{
    forwarded, forwarded_https, plain, read_body, secure_request, ClientAddr, Closing, HttpState, TlsConnection,
};

/// The largest request body.
const MAX_BODY: usize = 4 * 1024 * 1024;
/// Waits and streams open at once on this node, and of one user.
const MAX_OPEN: usize = 256;
pub(crate) const MAX_OPEN_PER_USER: usize = 16;

static OPEN: AtomicUsize = AtomicUsize::new(0);
static OPEN_BY_USER: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

/// One open wait or stream, counted for the node and its user until its thread ends (the gateway's calls count too).
pub(crate) struct Open(String);

/// Why no wait or stream could be opened.
pub(crate) enum Full {
    Node,
    User,
}

impl Open {
    pub(crate) fn take(user_id: &str) -> Result<Self, Full> {
        let mut by_user = lock(&OPEN_BY_USER);
        let by_user = by_user.get_or_insert_with(HashMap::new);
        let mine = by_user.get(user_id).copied().unwrap_or(0);
        if mine >= MAX_OPEN_PER_USER {
            return Err(Full::User);
        }
        if OPEN.fetch_add(1, Ordering::SeqCst) >= MAX_OPEN {
            OPEN.fetch_sub(1, Ordering::SeqCst);
            return Err(Full::Node);
        }
        by_user.insert(user_id.to_string(), mine + 1);
        Ok(Open(user_id.to_string()))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, Ordering::SeqCst);
        let mut by_user = lock(&OPEN_BY_USER);
        if let Some(by_user) = by_user.as_mut() {
            if let Some(count) = by_user.get_mut(&self.0) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    by_user.remove(&self.0);
                }
            }
        }
    }
}

/// Write an A2A stream into the response channel on the stream's thread: each frame (`None` is a keep-alive comment)
/// sent within `stall`, as the Assist stream sends ([`crate::stall::send_within`]), so a client that stops reading ends
/// the stream and gives back its thread and slot (HL-027); the stop check is the server stopping or the client gone,
/// polled at least every second while nothing comes.
fn write_stream(
    write: Box<dyn FnOnce(a2a::Sink<'_>, a2a::Stop<'_>) + Send>,
    tx: &mpsc::Sender<Chunk>,
    shutdown: &tokio::sync::watch::Receiver<bool>,
    stall: std::time::Duration,
) {
    let stop = || *shutdown.borrow() || tx.is_closed();
    let mut sink = |frame: Option<&str>| -> bool {
        if stop() {
            return false;
        }
        let text = frame.map_or_else(|| ": ping\n\n".to_string(), str::to_string);
        crate::stall::send_within(tx, Ok(Bytes::from(text)), stall).is_ok()
    };
    write(&mut sink, &stop);
}

/// 503 when the node has no room, 429 when the user has [`MAX_OPEN_PER_USER`] open.
pub(crate) fn busy(full: &Full) -> Response {
    let (status, text) = match full {
        Full::Node => (503, "too many A2A streams and waits on this server; try again"),
        Full::User => (
            429,
            "too many A2A streams and waits of yours are open; close one and try again",
        ),
    };
    Response::builder()
        .status(status)
        .header("retry-after", "5")
        .header("content-type", "text/plain; charset=utf-8")
        .body(axum::body::Body::from(text))
        .unwrap_or_else(|_| plain(status, text))
}

pub(crate) fn response_of(reply: Reply) -> Response {
    let mut response = Response::builder().status(reply.status);
    for (name, value) in reply.headers {
        response = response.header(name, value);
    }
    response
        .body(axum::body::Body::from(reply.body))
        .unwrap_or_else(|_| plain(500, "an A2A response header was not valid"))
}

fn header(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

pub(crate) fn origin_of(state: &HttpState, headers: &HeaderMap, over_tls: bool, peer: SocketAddr) -> Origin {
    Origin {
        https: over_tls || forwarded_https(headers, peer.ip(), state.guard.conf().addressing()),
        believed: state.guard.conf().addressing().believes(peer.ip()),
        host: header(headers, "host"),
        // a believed proxy's own values, from the hop the client address is read from (SEC-WEB-91)
        forwarded_proto: forwarded(headers, peer.ip(), state.guard.conf().addressing(), "x-forwarded-proto"),
        forwarded_host: forwarded(headers, peer.ip(), state.guard.conf().addressing(), "x-forwarded-host"),
        forwarded_port: forwarded(headers, peer.ip(), state.guard.conf().addressing(), "x-forwarded-port"),
    }
}

/// `GET /.well-known/agent-card.json`: the public card, 404 while the server is off. Public, so any page may read it.
pub(crate) async fn card(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let over_tls = request.extensions().get::<TlsConnection>().is_some();
    let origin = origin_of(&state, request.headers(), over_tls, peer);
    let mut response = response_of(a2a::card::public(&state.factory, &origin));
    response
        .headers_mut()
        .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    response
}

/// The methods and request headers a page of an allowed origin may use: the bindings' verbs, and the A2A sign-ins and
/// headers (a stream's resume included).
const CORS_METHODS: &str = "GET, POST, DELETE, OPTIONS";
const CORS_HEADERS: &str = "Authorization, Content-Type, Accept, A2A-Version, A2A-Extensions, X-API-Key, Last-Event-ID";

/// The request's `Origin` when the A2A server is on and `allow-origins` lists it (`moqui_llm::a2a::cors_allowed`).
fn allowed_origin(state: &HttpState, headers: &HeaderMap) -> Option<HeaderValue> {
    let origin = headers.get(header::ORIGIN)?;
    let text = origin.to_str().ok()?;
    (a2a::enabled(&state.factory) && a2a::cors_allowed(&state.factory, text)).then(|| origin.clone())
}

/// `/a2a` and `/a2a/{*rest}`: a browser's preflight answered here (an origin `allow-origins` does not list is 403, so
/// its page's request is never sent), every other request served and, from a listed origin, marked as allowed for it.
pub(crate) async fn handle(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    closing: Closing,
    request: Request,
) -> Response {
    let allowed = allowed_origin(&state, request.headers());
    let preflight =
        request.method() == Method::OPTIONS && request.headers().contains_key(header::ACCESS_CONTROL_REQUEST_METHOD);
    if preflight {
        let Some(origin) = allowed else {
            return plain(403, "this origin may not call the A2A server");
        };
        let mut response = plain(204, "");
        let headers = response.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static(CORS_METHODS),
        );
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static(CORS_HEADERS),
        );
        headers.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
        headers.append(header::VARY, HeaderValue::from_static("Origin"));
        return response;
    }
    let mut response = serve(State(state), ConnectInfo(peer), closing, request).await;
    if let Some(origin) = allowed {
        let headers = response.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        headers.append(header::VARY, HeaderValue::from_static("Origin"));
    }
    response
}

/// An `/a2a` request served. A wait or a stream ends with the listener the request came over, or with the process
/// when it came over none.
async fn serve(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Closing(closing): Closing,
    request: Request,
) -> Response {
    let over_tls = request.extensions().get::<TlsConnection>().is_some();
    let client = request
        .extensions()
        .get::<ClientAddr>()
        .map_or(peer.ip(), |client| client.0);
    let (parts, body) = request.into_parts();
    // nothing of the body is read while the protocol is off (SEC-AI-88): the route's gate (`http::carried`) answers first,
    // with the body dropped unread, and this check stays for a request the gate let through as the switch turned
    if !moqui_llm::a2a::enabled(&state.factory) {
        return plain(404, "the A2A server is off");
    }
    let declared = parts
        .headers
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    if declared.is_some_and(|length| length > MAX_BODY) {
        return plain(413, &format!("the request is over {MAX_BODY} bytes"));
    }
    let body = match read_body(&state, body, MAX_BODY).await {
        Ok(body) => body,
        Err(refused) => return refused.response(),
    };
    let mut headers: Vec<(String, String)> = Vec::new();
    for (name, value) in &parts.headers {
        if let Ok(value) = value.to_str() {
            headers.push((name.as_str().to_ascii_lowercase(), value.to_string()));
        }
    }
    let query = axum::extract::Query::<Vec<(String, String)>>::try_from_uri(&parts.uri)
        .map(|query| query.0)
        .unwrap_or_default();
    let origin = origin_of(&state, &parts.headers, over_tls, peer);
    let a2a_request = HttpRequest {
        method: parts.method.as_str().to_string(),
        path: parts.uri.path().strip_prefix("/a2a").unwrap_or_default().to_string(),
        query,
        headers,
        body: body.to_vec(),
        secure: secure_request(over_tls, &parts, peer.ip(), state.guard.conf().addressing()),
        client_ip: client.to_string(),
        origin,
    };
    let factory = Arc::clone(&state.factory);
    let job_factory = Arc::clone(&factory);
    let guard = Arc::clone(&state.guard);
    let (done, answer) = tokio::sync::oneshot::channel::<Answer>();
    let submitted = factory.request_pool().try_submit(Arc::clone(&factory), move || {
        let answer = a2a::serve(&job_factory, &a2a_request);
        if moqui_core::web::take_auth_failure() {
            guard.record(client, Event::AuthFailure);
        }
        let _ = done.send(answer);
        Ok(())
    });
    if submitted.is_err() {
        return state.guard.unavailable("the server is busy; try again");
    }
    let Ok(answer) = answer.await else {
        return plain(500, "the A2A request ended without a response");
    };
    match answer {
        Answer::Reply(reply) => response_of(reply),
        Answer::Later { user_id, finish } => {
            let open = match Open::take(&user_id) {
                Ok(open) => open,
                Err(full) => return busy(&full),
            };
            let (done, reply) = tokio::sync::oneshot::channel::<Reply>();
            let spawned = std::thread::Builder::new()
                .name("moqui-a2a-wait".to_string())
                .spawn(move || {
                    let _open = open;
                    // the wait stops when its listener closes or the client closed the request (its receiver dropped)
                    let answered = finish(&|| *closing.borrow() || done.is_closed());
                    let _ = done.send(answered);
                });
            if let Err(error) = spawned {
                return crate::http::internal_error(&format!("the A2A wait did not start: {error}"));
            }
            match reply.await {
                Ok(reply) => response_of(reply),
                Err(_) => plain(500, "the A2A wait ended without a response"),
            }
        }
        Answer::Stream { user_id, write } => {
            let open = match Open::take(&user_id) {
                Ok(open) => open,
                Err(full) => return busy(&full),
            };
            let (tx, rx) = mpsc::channel::<Chunk>(64);
            let spawned = std::thread::Builder::new()
                .name("moqui-a2a-sse".to_string())
                .spawn(move || {
                    let _open = open;
                    write_stream(write, &tx, &closing, super::sse::SEND_STALL);
                });
            if let Err(error) = spawned {
                return crate::http::internal_error(&format!("the A2A stream did not start: {error}"));
            }
            Response::builder()
                .status(200)
                .header("content-type", "text/event-stream; charset=utf-8")
                .header("cache-control", "no-cache, no-store")
                .header("x-accel-buffering", "no")
                .body(axum::body::Body::new(ChannelBody::new(rx)))
                .unwrap_or_else(|_| plain(500, "the A2A stream header was not valid"))
        }
    }
}

#[cfg(test)]
#[path = "a2a_tests.rs"]
mod tests;
