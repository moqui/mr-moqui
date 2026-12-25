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
//! or a person's own server, leaves the request workers to the rest; past them it is told to try again. A webhook takes
//! its turn once its signature is good ([`moqui_core::service::chat_bridge::webhook_refused`]); before that it is one of
//! its sender's, of whose requests to a bridge [`CHECKED_AT_ONCE`] are checked at once.
//!
//! No session, cookie or CSRF token is read: a network is no user. The adapters are the `channels` feature's
//! (crates/moqui-channels); without it every bridge answers as an unsigned request.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};

use axum::extract::{ConnectInfo, Path, Request, State};
use axum::response::Response;
use axum::Router;
use moqui_core::context::ExecutionContextFactory;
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
/// The signatures of one sender's webhooks to one bridge checked at once.
const CHECKED_AT_ONCE: usize = 2;
/// The signatures of all the webhooks to one bridge checked at once, apart from those worked.
const CHECKS_AT_ONCE: usize = 4;
/// Those that wait for one of these, from every sender together.
const CHECKS_WAITING: usize = 256;
/// The webhooks of one bridge, or of one sender to it, that wait for one of those to end.
const WAITING: usize = 64;

/// The bridges with webhooks in hand, those whose signatures are checked, and the senders of them (the bridge and the
/// sender's key in the guard's table).
#[derive(Default)]
struct Lines(Mutex<HashMap<String, Line>>);

struct Line {
    places: Arc<Semaphore>,
    /// Its webhooks worked and waiting.
    requests: usize,
}

/// A webhook's place in its line, given back when dropped.
struct Turn {
    lines: Arc<Lines>,
    line: String,
    _held: Option<OwnedSemaphorePermit>,
    /// The turn it has in a line before this one, held as long.
    _before: Option<Box<Turn>>,
}

impl Lines {
    /// The turn of a webhook of `bridge`, whose signature is good, waited for; none when too many wait already.
    async fn turn(self: &Arc<Self>, bridge: &str) -> Option<Turn> {
        self.turn_of(bridge.to_string(), AT_ONCE, WAITING).await
    }

    /// The turn of a webhook from `sender` to `bridge` to have its signature checked; none when too many of theirs, or of
    /// all senders', wait. The sender's own turn first, so [`CHECKED_AT_ONCE`] of theirs at most wait for the bridge's.
    async fn check(self: &Arc<Self>, bridge: &str, sender: IpAddr) -> Option<Turn> {
        // a space is in no bridge's id
        let own = self
            .turn_of(format!("{bridge} {sender}"), CHECKED_AT_ONCE, WAITING)
            .await?;
        let mut turn = self
            .turn_of(format!("{bridge} checks"), CHECKS_AT_ONCE, CHECKS_WAITING)
            .await?;
        turn._before = Some(Box::new(own));
        Some(turn)
    }

    async fn turn_of(self: &Arc<Self>, name: String, at_once: usize, waiting: usize) -> Option<Turn> {
        let places = {
            let mut lines = lock(&self.0);
            let line = lines.entry(name.clone()).or_insert_with(|| Line {
                places: Arc::new(Semaphore::new(at_once)),
                requests: 0,
            });
            if line.requests >= at_once.saturating_add(waiting) {
                return None;
            }
            line.requests += 1;
            Arc::clone(&line.places)
        };
        // counted from here on, also when the caller goes away while it waits
        let mut turn = Turn {
            lines: Arc::clone(self),
            line: name,
            _held: None,
            _before: None,
        };
        turn._held = places.acquire_owned().await.ok();
        Some(turn)
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut lines = lock(&self.lines.0);
        if let Some(line) = lines.get_mut(&self.line) {
            line.requests -= 1;
            if line.requests == 0 {
                lines.remove(&self.line);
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
pub(crate) fn record(factory: &ExecutionContextFactory, on: bool) {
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
    let lines = state.factory.extension(|_| Lines::default());
    let (bridge, request) = (Arc::new(bridge), Arc::new(request));
    let Some(turn) = lines.check(&bridge, state.guard.key(client)).await else {
        return state.guard.unavailable("the bridge is busy; try again");
    };
    let (id, sent) = (Arc::clone(&bridge), Arc::clone(&request));
    let refused = worked(&state, turn, move |factory| {
        moqui_core::service::chat_bridge::webhook_refused(factory, &id, &sent)
    });
    let answer = match refused.await {
        Err(response) => return response,
        Ok(Some(refused)) => refused,
        Ok(None) => {
            let Some(turn) = lines.turn(&bridge).await else {
                return state.guard.unavailable("the bridge is busy; try again");
            };
            let answer = worked(&state, turn, move |factory| {
                moqui_core::service::chat_bridge::webhook(factory, &bridge, &request)
            });
            match answer.await {
                Ok(answer) => answer,
                Err(response) => return response,
            }
        }
    };
    if answer.auth_failure {
        state.guard.record(client, Event::AuthFailure);
    }
    response_of(answer)
}

/// `work` on a request worker, which holds `turn` until it is done.
///
/// # Errors
///
/// The answer when no worker takes it, or it ends with no result.
async fn worked<T: Send + 'static>(
    state: &HttpState,
    turn: Turn,
    work: impl FnOnce(&Arc<ExecutionContextFactory>) -> T + Send + 'static,
) -> Result<T, Response> {
    let factory = Arc::clone(&state.factory);
    let (done, answer) = tokio::sync::oneshot::channel();
    let submitted = state
        .factory
        .request_pool()
        .try_submit(Arc::clone(&state.factory), move || {
            let _turn = turn;
            let _ = done.send(work(&factory));
            Ok(())
        });
    if submitted.is_err() {
        return Err(state.guard.unavailable("the server is busy; try again"));
    }
    answer
        .await
        .map_err(|_| plain(500, "the webhook ended without a response"))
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

    use super::{Lines, AT_ONCE, CHECKED_AT_ONCE, CHECKS_AT_ONCE, CHECKS_WAITING};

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

    /// The checks of one sender's signatures wait for each other; the bridge's places and another sender's are free.
    #[tokio::test]
    async fn a_senders_checks_take_none_of_the_bridges_places() {
        let lines = Arc::new(Lines::default());
        let [one, other] = ["192.0.2.1", "192.0.2.2"].map(|ip| ip.parse().unwrap());
        let mut checks = Vec::new();
        for _ in 0..CHECKED_AT_ONCE {
            checks.push(lines.check("A", one).await.unwrap());
        }
        let next = tokio::spawn({
            let lines = Arc::clone(&lines);
            async move { lines.check("A", one).await.is_some() }
        });
        tokio::task::yield_now().await;
        assert!(!next.is_finished(), "it waits");
        assert!(lines.check("A", other).await.is_some());
        for _ in 0..AT_ONCE {
            checks.push(lines.turn("A").await.unwrap());
        }
        drop(checks);
        assert!(next.await.unwrap());
        assert!(super::lock(&lines.0).is_empty());
    }

    /// The checks of a bridge's many senders wait for each other, and take none of another bridge's.
    #[tokio::test]
    async fn the_checks_of_many_senders_take_turns() {
        let lines = Arc::new(Lines::default());
        let sender = |n: usize| format!("192.0.2.{n}").parse().unwrap();
        let mut checks = Vec::new();
        for n in 0..CHECKS_AT_ONCE {
            checks.push(lines.check("A", sender(n)).await.unwrap());
        }
        let next = tokio::spawn({
            let lines = Arc::clone(&lines);
            async move { lines.check("A", sender(200)).await.is_some() }
        });
        tokio::task::yield_now().await;
        assert!(!next.is_finished(), "it waits");
        assert!(lines.check("B", sender(200)).await.is_some());
        assert!(lines.turn("A").await.is_some(), "a place to work one is free");
        checks.pop();
        assert!(next.await.unwrap());
        drop(checks);
        assert!(super::lock(&lines.0).is_empty());
    }

    /// As many checks of a bridge as may wait do; one more is refused, and leaves nothing behind.
    #[tokio::test]
    async fn the_checks_of_a_bridge_that_wait_have_an_end() {
        let lines = Arc::new(Lines::default());
        let sender = |n: usize| format!("198.51.{}.{}", n / 250, n % 250).parse().unwrap();
        let mut checks = Vec::new();
        for n in 0..CHECKS_AT_ONCE {
            checks.push(lines.check("A", sender(n)).await.unwrap());
        }
        let waiting: Vec<_> = (CHECKS_AT_ONCE..CHECKS_AT_ONCE + CHECKS_WAITING)
            .map(|n| {
                let lines = Arc::clone(&lines);
                tokio::spawn(async move { lines.check("A", sender(n)).await.is_some() })
            })
            .collect();
        while super::lock(&lines.0)["A checks"].requests < CHECKS_AT_ONCE + CHECKS_WAITING {
            tokio::task::yield_now().await;
        }
        assert!(lines.check("A", sender(1000)).await.is_none());
        drop(checks);
        for check in waiting {
            assert!(check.await.unwrap(), "those before it have their turn");
        }
        assert!(super::lock(&lines.0).is_empty());
    }
}
