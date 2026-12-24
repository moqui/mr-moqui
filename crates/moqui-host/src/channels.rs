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

//! The chat bridges' web routes (plans/archive/Comms-Framework.md §4.3 "Webhooks", C4-SMS; docs/interfaces/SMS.md), mounted
//! always and answering as an unknown path unless `channels@webhooks-enabled` is true, read on each request
//! (plans/archive/Runtime-Config.md §3.8, `http::carried`):
//!
//! - `POST /channels/{chatBridgeId}/webhook`: a network's webhook. The raw body is read first, within
//!   `channels@webhook-max-bytes` (a larger declared or sent body is 413 before anything else), then handed with the
//!   headers to the bridge's adapter on a request worker in a fresh context
//!   ([`moqui_core::service::chat_bridge::webhook`]), which checks the network's signature over those bytes and a replay
//!   window before it parses them. A refused signature counts for web protection as a refused login does. A bridge id
//!   that is no bridge's (or not even an id), one without its adapter in this build, and a disabled bridge to anyone but
//!   its network all get the answer of an unsigned request, so bridge ids cannot be probed.
//! - `GET /channels/{chatBridgeId}/media/{token}`: a file of a message that went to that bridge, for the network to
//!   fetch (an MMS picture); the token is signed and runs out ([`moqui_core::service::chat_bridge::media`]).
//!
//! A bridge has at most [`AT_ONCE`] webhooks worked at once and [`WAITING`] that wait for their turn, so a busy network,
//! or a person's own server, leaves the request workers to the rest; past them it is told to try again.
//!
//! No session, cookie or CSRF token is read: a network is no user. The adapters are the `channels` feature's
//! (crates/moqui-channels); without it every bridge answers as an unsigned request.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::extract::{ConnectInfo, Path, Request, State};
use axum::response::Response;
use axum::Router;
use moqui_core::service::chat_bridge::{WebhookRequest, WebhookResponse};
use moqui_lib::sync::lock;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::guard::Event;
use crate::http::{plain, read_body, ClientAddr, HttpState};

/// The largest webhook body read.
const MAX_BYTES_PROPERTY: &str = "channels@webhook-max-bytes";
const DEFAULT_MAX_BYTES: usize = 256 * 1024;
/// The webhooks of one bridge worked at once, a quarter of the request workers' default.
const AT_ONCE: usize = 4;
/// The webhooks of one bridge that wait for one of those to end.
const WAITING: usize = 64;

/// The bridges with webhooks in hand.
#[derive(Default)]
struct Lines(Mutex<HashMap<String, Line>>);

struct Line {
    places: Arc<Semaphore>,
    /// Its webhooks worked and waiting.
    requests: usize,
}

/// A webhook's place among its bridge's, given back when dropped.
struct Turn {
    lines: Arc<Lines>,
    bridge: String,
    _held: Option<OwnedSemaphorePermit>,
}

impl Lines {
    /// The turn of a webhook of `bridge`, waited for; none when too many wait already.
    async fn turn(self: &Arc<Self>, bridge: &str) -> Option<Turn> {
        let places = {
            let mut lines = lock(&self.0);
            let line = lines.entry(bridge.to_string()).or_insert_with(|| Line {
                places: Arc::new(Semaphore::new(AT_ONCE)),
                requests: 0,
            });
            if line.requests >= AT_ONCE + WAITING {
                return None;
            }
            line.requests += 1;
            Arc::clone(&line.places)
        };
        // counted from here on, also when the caller goes away while it waits
        let mut turn = Turn {
            lines: Arc::clone(self),
            bridge: bridge.to_string(),
            _held: None,
        };
        turn._held = places.acquire_owned().await.ok();
        Some(turn)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut lines = lock(&self.lines.0);
        if let Some(line) = lines.get_mut(&self.bridge) {
            line.requests -= 1;
            if line.requests == 0 {
                lines.remove(&self.bridge);
            }
        }
    }
}

/// Add the routes; `http::carried` puts them behind their switch.
pub(crate) fn routes(app: Router<Arc<HttpState>>) -> Router<Arc<HttpState>> {
    app.route("/channels/{bridge}/webhook", axum::routing::post(webhook))
        .route("/channels/{bridge}/media/{token}", axum::routing::get(media))
}

/// The webhooks' row in the startup report, as their switch turns on or off (at the start and while the server runs).
pub(crate) fn record(factory: &moqui_core::context::ExecutionContextFactory, on: bool) {
    use moqui_core::startup::{integration, State};
    let state = if on {
        State::on("/channels/{chatBridgeId}/webhook and /media/")
    } else {
        State::off(format!(
            "{} is not true",
            moqui_core::listeners::carried::WEBHOOKS.selector
        ))
    };
    integration(factory, "Chat bridge webhooks", state);
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn response_of(answer: WebhookResponse) -> Response {
    Response::builder()
        .status(answer.status)
        .header("content-type", answer.content_type)
        .header("cache-control", "no-store")
        .body(axum::body::Body::from(answer.body))
        .unwrap_or_else(|_| plain(500, "the response was not valid"))
}

async fn webhook(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(bridge): Path<String>,
    request: Request,
) -> Response {
    let client = request
        .extensions()
        .get::<ClientAddr>()
        .map_or(peer.ip(), |client| client.0);
    if !valid_id(&bridge) {
        state.guard.record(client, Event::AuthFailure);
        return response_of(WebhookResponse::not_signed());
    }
    let (parts, body) = request.into_parts();
    let limit = moqui_core::context::conf_env::setting(MAX_BYTES_PROPERTY)
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|limit| *limit > 0)
        .unwrap_or(DEFAULT_MAX_BYTES);
    let declared = parts
        .headers
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    if declared.is_some_and(|length| length > limit) {
        return plain(413, &format!("the request is over {limit} bytes"));
    }
    let body = match read_body(&state, body, limit).await {
        Ok(body) => body,
        Err(refused) => return refused.response(),
    };
    let mut headers: Vec<(String, String)> = Vec::new();
    for (name, value) in &parts.headers {
        let Ok(value) = value.to_str() else { continue };
        let name = name.as_str().to_ascii_lowercase();
        match headers.iter_mut().find(|(known, _)| *known == name) {
            Some((_, joined)) => {
                joined.push_str(", ");
                joined.push_str(value);
            }
            None => headers.push((name, value.to_string())),
        }
    }
    // over HTTP/2 the host is the URI's authority: kept as `host`, which a webhook through an edge node goes by
    // (plans/archive/Edge-Node2.md §4.1)
    if !headers.iter().any(|(name, _)| name == "host") {
        if let Some(authority) = parts.uri.authority() {
            headers.push(("host".to_string(), authority.as_str().to_string()));
        }
    }
    let request = WebhookRequest {
        method: parts.method.as_str().to_string(),
        // as received, for a network that signs the URL it posted to (chat_bridge::webhook_public_url)
        url: parts
            .uri
            .path_and_query()
            .map_or_else(|| parts.uri.path().to_string(), |path| path.as_str().to_string()),
        headers,
        body: body.to_vec(),
        client_ip: client.to_string(),
        now_millis: jiff::Timestamp::now().as_millisecond(),
    };
    let factory = Arc::clone(&state.factory);
    let Some(turn) = factory.extension(|_| Lines::default()).turn(&bridge).await else {
        return state.guard.unavailable("the bridge is busy; try again");
    };
    let job_factory = Arc::clone(&factory);
    let (done, answer) = tokio::sync::oneshot::channel::<WebhookResponse>();
    let submitted = factory.request_pool().try_submit(Arc::clone(&factory), move || {
        let _turn = turn;
        let _ = done.send(moqui_core::service::chat_bridge::webhook(
            &job_factory,
            &bridge,
            &request,
        ));
        Ok(())
    });
    if submitted.is_err() {
        return state.guard.unavailable("the server is busy; try again");
    }
    let Ok(answer) = answer.await else {
        return plain(500, "the webhook ended without a response");
    };
    if answer.auth_failure {
        state.guard.record(client, Event::AuthFailure);
    }
    response_of(answer)
}

async fn media(
    State(state): State<Arc<HttpState>>,
    Path((bridge, token)): Path<(String, String)>,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
) -> Response {
    if !valid_id(&bridge) || token.len() > 200 {
        return plain(404, "not found");
    }
    // the host name, by which an edge node serves a pairing's files at its own name only (plans/archive/Edge-Node2.md §4.1)
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
        .or_else(|| uri.authority().map(|authority| authority.as_str().to_string()));
    let factory = Arc::clone(&state.factory);
    let job_factory = Arc::clone(&factory);
    let (done, answer) = tokio::sync::oneshot::channel();
    let submitted = factory.request_pool().try_submit(Arc::clone(&factory), move || {
        let now = jiff::Timestamp::now().as_millisecond();
        let _ = done.send(moqui_core::service::chat_bridge::media_answer(
            &job_factory,
            host.as_deref(),
            &bridge,
            &token,
            now,
        ));
        Ok(())
    });
    if submitted.is_err() {
        return state.guard.unavailable("the server is busy; try again");
    }
    match answer.await {
        Ok(moqui_core::service::chat_bridge::MediaAnswer::HeldByBoth(text)) => plain(409, &text),
        Ok(moqui_core::service::chat_bridge::MediaAnswer::File(file)) => {
            let name: String = file
                .file_name
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
                .collect();
            Response::builder()
                .status(200)
                .header("content-type", file.content_type)
                .header("content-disposition", format!("attachment; filename=\"{name}\""))
                .header("x-content-type-options", "nosniff")
                .header("cache-control", "private, no-store")
                .body(axum::body::Body::from(file.bytes))
                .unwrap_or_else(|_| plain(500, "the response was not valid"))
        }
        _ => plain(404, "not found"),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Lines, AT_ONCE};

    /// A bridge's webhooks take turns, a few at once, and another bridge's go on beside them.
    #[tokio::test]
    async fn a_bridges_webhooks_take_turns_and_leave_the_others_room() {
        let lines = Arc::new(Lines::default());
        let mut turns = Vec::new();
        for _ in 0..AT_ONCE {
            turns.push(lines.turn("A").await.unwrap());
        }
        let next = tokio::spawn({
            let lines = Arc::clone(&lines);
            async move { lines.turn("A").await.is_some() }
        });
        tokio::task::yield_now().await;
        assert!(!next.is_finished(), "it waits");
        assert!(lines.turn("B").await.is_some());
        turns.pop();
        assert!(next.await.unwrap());
        drop(turns);
        assert!(super::lock(&lines.0).is_empty());
    }
}
