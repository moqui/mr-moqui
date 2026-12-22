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

//! The MCP server's routes (`moqui_llm::mcp`, docs/ai/MCP.md): `/mcp` (Streamable HTTP, POST only) and the public
//! documents, `/mcp/server-card`, `/mcp/setup`, `/.well-known/mcp.json` and `/.well-known/ai-catalog.json`; each is
//! 404 while the server is off. The body is read whole (at most 4 MiB) and served on a request worker, which
//! authenticates and answers; a retry that waits for its owner's decision waits on a thread of its own, counted with
//! the A2A waits and streams of its user (16 at most, one more is 429). A refused login counts for web protection.
//!
//! With `oauth-enabled`, its OAuth 2.1 routes too (`moqui_llm::mcp::oauth`): the metadata documents
//! `/.well-known/oauth-protected-resource` (and `.../mcp`) and `/.well-known/oauth-authorization-server`, and the
//! endpoints `/oauth/mcp/register` and `/oauth/mcp/token` (a small body, no cookie read, served on a request worker).
//! The consent page `/oauth/mcp/authorize` is the webroot's screen `oauth/mcp`.

// hemp: framework:interface/McpServer
use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::response::Response;
use moqui_llm::mcp::{self, Answer, HttpRequest, Reply};

use super::a2a::{busy, origin_of, response_of, Open};
use crate::guard::Event;
use crate::http::{plain, read_body, secure_request, ClientAddr, Closing, HttpState, TlsConnection};

/// The largest request body.
const MAX_BODY: usize = 4 * 1024 * 1024;

/// A public document of the server: the path after the last `/` names it.
pub(crate) async fn document(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let over_tls = request.extensions().get::<TlsConnection>().is_some();
    let origin = origin_of(&state, request.headers(), over_tls, peer);
    let which = request.uri().path().rsplit('/').next().unwrap_or_default().to_string();
    response_of(mcp::server::document(&state.factory, &which, &origin))
}

/// An OAuth metadata document by its path.
pub(crate) async fn oauth_document(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let over_tls = request.extensions().get::<TlsConnection>().is_some();
    let origin = origin_of(&state, request.headers(), over_tls, peer);
    let path = request.uri().path().to_string();
    response_of(mcp::oauth::document(&state.factory, &path, &origin))
}

/// The largest body of a registration or a token request.
const MAX_OAUTH_BODY: usize = 64 * 1024;

/// `/oauth/mcp/register` and `/oauth/mcp/token`, by the last segment of the path.
pub(crate) async fn oauth_endpoint(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    if !mcp::oauth::enabled(&state.factory) {
        return plain(404, "OAuth is off on this server");
    }
    let over_tls = request.extensions().get::<TlsConnection>().is_some();
    let client = request
        .extensions()
        .get::<ClientAddr>()
        .map_or(peer.ip(), |client| client.0);
    let register = request.uri().path().ends_with("/register");
    let (parts, body) = request.into_parts();
    let declared = parts
        .headers
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    if declared.is_some_and(|length| length > MAX_OAUTH_BODY) {
        return plain(413, &format!("the request is over {MAX_OAUTH_BODY} bytes"));
    }
    let body = match read_body(&state, body, MAX_OAUTH_BODY).await {
        Ok(body) => body,
        Err(refused) => return refused.response(),
    };
    let mut headers: Vec<(String, String)> = Vec::new();
    for (name, value) in &parts.headers {
        if let Ok(value) = value.to_str() {
            headers.push((name.as_str().to_ascii_lowercase(), value.to_string()));
        }
    }
    let origin = origin_of(&state, &parts.headers, over_tls, peer);
    let oauth_request = HttpRequest {
        method: parts.method.as_str().to_string(),
        path: parts.uri.path().to_string(),
        query: Vec::new(),
        headers,
        body: body.to_vec(),
        secure: secure_request(over_tls, &parts, peer.ip(), state.guard.conf().addressing()),
        client_ip: client.to_string(),
        origin,
    };
    let job_factory = Arc::clone(&state.factory);
    let served = crate::http::admission::run(
        Arc::clone(&state.factory),
        Arc::clone(&state.guard),
        state.guard.conf().queue_timeout,
        move || {
            if register {
                mcp::oauth::register(&job_factory, &oauth_request)
            } else {
                mcp::oauth::token(&job_factory, &oauth_request)
            }
        },
    )
    .await;
    match served {
        Ok(reply) => response_of(reply),
        Err(refusal) => refusal.response(&state.guard),
    }
}

/// `/mcp`. A wait ends with the listener the request came over, or with the process when it came over none.
pub(crate) async fn handle(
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
    if !moqui_llm::mcp::enabled(&state.factory) {
        return plain(404, "the MCP server is off");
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
    let origin = origin_of(&state, &parts.headers, over_tls, peer);
    let mcp_request = HttpRequest {
        method: parts.method.as_str().to_string(),
        path: String::new(),
        query: Vec::new(),
        headers,
        body: body.to_vec(),
        secure: secure_request(over_tls, &parts, peer.ip(), state.guard.conf().addressing()),
        client_ip: client.to_string(),
        origin,
    };
    // the shared admission (queue age, abandonment, overload; HL-006)
    let job_factory = Arc::clone(&state.factory);
    let guard = Arc::clone(&state.guard);
    let served = crate::http::admission::run(
        Arc::clone(&state.factory),
        Arc::clone(&state.guard),
        state.guard.conf().queue_timeout,
        move || {
            let answer: Answer = mcp::serve(&job_factory, &mcp_request);
            if moqui_core::web::take_auth_failure() {
                guard.record(client, Event::AuthFailure);
            }
            answer
        },
    )
    .await;
    let answer = match served {
        Ok(answer) => answer,
        Err(refusal) => return refusal.response(&state.guard),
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
                .name("moqui-mcp-wait".to_string())
                .spawn(move || {
                    let _open = open;
                    let answered = finish(&|| *closing.borrow() || done.is_closed());
                    let _ = done.send(answered);
                });
            if let Err(error) = spawned {
                return crate::http::internal_error(&format!("the MCP wait did not start: {error}"));
            }
            match reply.await {
                Ok(reply) => response_of(reply),
                Err(_) => plain(500, "the MCP wait ended without a response"),
            }
        }
        // the server answers no request with a stream
        Answer::Stream { .. } => plain(500, "the MCP server does not stream"),
    }
}
