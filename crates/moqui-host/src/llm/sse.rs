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

//! `GET /assist/runs/{runId}/events`: a run's events as Server-Sent Events. The stored events after the client's
//! sequence (`Last-Event-ID`, else `?after=`) are replayed from `AgentRunEvent`, then the stream follows the node's
//! hub (`moqui_llm::run::hub`): the run's live events when this node works it, else the stored ones the remote
//! tail reads every 400 ms. A stored event has its sequence as its `id:`; a live one has none. `: ping` goes out every
//! 15 seconds; the stream ends when the run ends or pauses. `GET /assist/runs/{runId}/events.json?after=` is the
//! catch-up of a client that polls: the stored events after the sequence, as JSON.
//!
//! Both authenticate as `/notws` does (the session cookie, else a `login_key` header, with the origin check), and only
//! the run's owner sees a run, with `AgentUse`: for anyone else it is not found. An open stream asks about its
//! credential, account and permission again about once a minute, as the sockets do, and ends when they no longer stand.
//! The stream is written by a thread of its own into the response body ([`crate::channel_body::ChannelBody`]), so it holds no
//! request worker; at most 256 are open on a node,
//! and one more is answered 503 with `Retry-After`; at most 16 are one user's, and that user's next one is answered 429
//! (SEC-AI-06), so one client does not hold every stream of the node. A client that takes nothing for a minute ends its stream. The stream follows the hub with a `Follower`, which fills a gap
//! in the stored sequence from the database.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use bytes::Bytes;
use moqui_core::context::{ErrorKind, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::user::verify_session_cookie;
use moqui_lib::sync::lock;
use moqui_llm::run::{self, events};
use serde_json::{json, Value as Json};
use tokio::sync::mpsc;

use crate::channel_body::{ChannelBody, Chunk};
use crate::http::{plain, Closing, HttpState};
use crate::notws::{key_user, origin_allowed, session_cookie, session_user, RequestSite};

/// Event streams open at once on this node; one more is answered 503, and the client tries again.
const MAX_STREAMS: usize = 256;
/// Event streams of one user open at once on this node; one more is answered 429 (SEC-AI-06), as an A2A wait is.
pub(crate) const MAX_STREAMS_PER_USER: usize = 16;
/// How long the stream's thread waits for a client that takes nothing before it ends the stream.
pub(crate) const SEND_STALL: std::time::Duration = std::time::Duration::from_secs(60);

static STREAMS: AtomicUsize = AtomicUsize::new(0);
static STREAMS_BY_USER: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

/// One open stream, counted for the node and its user until its thread ends.
pub(crate) struct Open(String);

/// Why no stream could be opened.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Full {
    Node,
    User,
}

impl Open {
    pub(crate) fn take(user_id: &str) -> Result<Self, Full> {
        let mut by_user = lock(&STREAMS_BY_USER);
        let by_user = by_user.get_or_insert_with(HashMap::new);
        let mine = by_user.get(user_id).copied().unwrap_or(0);
        if mine >= MAX_STREAMS_PER_USER {
            return Err(Full::User);
        }
        if STREAMS.fetch_add(1, Ordering::SeqCst) >= MAX_STREAMS {
            STREAMS.fetch_sub(1, Ordering::SeqCst);
            return Err(Full::Node);
        }
        by_user.insert(user_id.to_string(), mine + 1);
        Ok(Open(user_id.to_string()))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        STREAMS.fetch_sub(1, Ordering::SeqCst);
        let mut by_user = lock(&STREAMS_BY_USER);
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

/// 503 when the node has no room, 429 when the user has [`MAX_STREAMS_PER_USER`] open; both with `Retry-After`.
fn busy(full: &Full) -> Response {
    let (status, text) = match full {
        Full::Node => (503, "too many event streams"),
        Full::User => (429, "too many event streams of yours are open; close one and try again"),
    };
    Response::builder()
        .status(status)
        .header("retry-after", "5")
        .header("content-type", "text/plain; charset=utf-8")
        .body(axum::body::Body::from(text))
        .unwrap_or_else(|_| plain(status, text))
}

/// What a stream was opened with, and the address it came from, asked about again while it is open.
#[derive(Clone)]
pub(super) struct Opened {
    credential: Credential,
    client: String,
}

#[derive(Clone)]
enum Credential {
    Session(String),
    /// The stored hash of a login key.
    LoginKey(String),
}

impl Opened {
    /// Whether it is still `user_id`'s, whose account is open and holds `AgentUse`. Read in the context in place.
    pub(super) fn stands(&mut self, factory: &ExecutionContextFactory, user_id: &str) -> Result<bool, moqui_lib::error::Error> {
        let user = match &mut self.credential {
            Credential::Session(id) => {
                // a re-authentication gives the session a new id, which the stream stands on from then
                *id = moqui_core::user::session::current_id(factory, id);
                crate::notws::user_of(factory, id, &self.client)?
            }
            Credential::LoginKey(hash) => crate::notws::key_user_of(hash, &self.client)?,
        };
        Ok(user.as_deref() == Some(user_id)
            && !moqui_core::user::user_account_closed(user_id)?
            && moqui_core::user::user_has_permission(user_id, "AgentUse")?)
    }
}

/// The user of the request, as `/notws` finds it, and what it came with; else the response to send.
pub(super) async fn user_of(
    state: &HttpState,
    headers: &HeaderMap,
    site: &RequestSite,
) -> Result<(String, Opened), Box<Response>> {
    if !origin_allowed(&state.factory, headers, site, "agent run events") {
        return Err(Box::new(plain(403, "origin not allowed")));
    }
    let factory = Arc::clone(&state.factory);
    let client = site.client_text();
    let from = client.clone();
    let (credential, loaded) = match session_cookie(headers, site.https()) {
        Some(cookie) => {
            let session_id = match verify_session_cookie(&cookie) {
                Ok(Some(id)) if !id.is_empty() => id,
                Ok(_) | Err(_) => return Err(Box::new(plain(401, "unauthorized"))),
            };
            (
                Credential::Session(session_id.clone()),
                tokio::task::spawn_blocking(move || session_user(factory, session_id, from).map(|user| (user, false)))
                    .await,
            )
        }
        None => {
            let Some(key) = headers
                .get("login_key")
                .and_then(|value| value.to_str().ok())
                .filter(|key| !key.is_empty())
                .map(str::to_string)
            else {
                return Err(Box::new(plain(401, "unauthorized")));
            };
            let hash = match moqui_core::user::hash_login_key(&key) {
                Ok(hash) => hash,
                Err(err) => return Err(Box::new(crate::http::internal_error(err.message()))),
            };
            (
                Credential::LoginKey(hash),
                tokio::task::spawn_blocking(move || key_user(factory, key, from)).await,
            )
        }
    };
    let loaded = loaded.map(|result| {
        result.map(|(user, failed)| {
            if failed {
                site.record_auth_failure(state);
            }
            user
        })
    });
    match loaded {
        Ok(Ok(Some(user_id))) => Ok((user_id, Opened { credential, client })),
        Ok(Ok(None)) => Err(Box::new(plain(401, "unauthorized"))),
        Ok(Err(err)) if err.kind() == ErrorKind::Unavailable => {
            Err(Box::new(state.guard.unavailable("service unavailable")))
        }
        Ok(Err(err)) => Err(Box::new(crate::http::internal_error(err.message()))),
        Err(_) => Err(Box::new(plain(500, "request worker stopped"))),
    }
}

/// The sequence the client has: `Last-Event-ID`, else `?after=`, else 0.
fn after_of(headers: &HeaderMap, query: &HashMap<String, String>) -> i64 {
    headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .or_else(|| query.get("after").map(String::as_str))
        .and_then(|text| text.trim().parse::<i64>().ok())
        .filter(|seq| *seq >= 0)
        .unwrap_or(0)
}

/// Whether `user_id` owns the run and holds `AgentUse`, read in a context of its own.
fn owns(factory: &Arc<ExecutionContextFactory>, run_id: &str, user_id: &str) -> Result<bool, moqui_lib::error::Error> {
    let Some(facade) = factory.entity() else {
        return Err(moqui_lib::error::Error::new("the entity facade is not installed"));
    };
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    Ok(run::run_owner(&facade, run_id)?.as_deref() == Some(user_id)
        && moqui_core::user::user_has_permission(user_id, "AgentUse")?)
}

async fn owner_checked(
    state: &HttpState,
    headers: &HeaderMap,
    site: &RequestSite,
    run_id: &str,
) -> Result<(String, Opened), Box<Response>> {
    let (user_id, opened) = user_of(state, headers, site).await?;
    let factory = Arc::clone(&state.factory);
    let run_id = run_id.to_string();
    let owner = user_id.clone();
    match tokio::task::spawn_blocking(move || owns(&factory, &run_id, &owner)).await {
        Ok(Ok(true)) => Ok((user_id, opened)),
        Ok(Ok(false)) => Err(Box::new(plain(404, "not found"))),
        Ok(Err(error)) => Err(Box::new(crate::http::internal_error(error.message()))),
        Err(_) => Err(Box::new(plain(500, "the lookup stopped"))),
    }
}

/// `GET /assist/runs/{runId}/events`.
pub(crate) async fn events(
    State(state): State<Arc<HttpState>>,
    Path(run_id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    Closing(closing): Closing,
    site: RequestSite,
) -> Response {
    let (user_id, opened) = match owner_checked(&state, &headers, &site, &run_id).await {
        Ok(found) => found,
        Err(response) => return *response,
    };
    let after = after_of(&headers, &query);
    let open = match Open::take(&user_id) {
        Ok(open) => open,
        Err(full) => return busy(&full),
    };
    let (tx, rx) = mpsc::channel::<Chunk>(64);
    let factory = Arc::clone(&state.factory);
    // the stream ends with the listener the request came over, or with the process when it came over none
    let spawned = std::thread::Builder::new()
        .name("moqui-agent-sse".to_string())
        .spawn(move || {
            let _open = open;
            let opened = std::cell::RefCell::new(opened);
            let stands = || opened.borrow_mut().stands(&factory, &user_id);
            stream(&factory, &run_id, after, &tx, &closing, &stands);
        });
    if let Err(error) = spawned {
        return crate::http::internal_error(&format!("the event stream did not start: {error}"));
    }
    Response::builder()
        .status(200)
        .header("content-type", "text/event-stream; charset=utf-8")
        .header("cache-control", "no-cache, no-store")
        .header("x-accel-buffering", "no")
        .body(axum::body::Body::new(ChannelBody::new(rx)))
        .unwrap_or_else(|_| plain(500, "the event stream header was not valid"))
}

/// One SSE frame: a stored event with its `id:`, a live one without.
fn frame(seq: Option<i64>, event_type: &str, payload: &Json) -> String {
    let data = json!({"seq": seq, "type": event_type, "payload": payload});
    match seq {
        Some(seq) => format!("id: {seq}\nevent: {event_type}\ndata: {data}\n\n"),
        None => format!("event: {event_type}\ndata: {data}\n\n"),
    }
}

/// The Assist reader of a run's events ([`run::stream::Reader`]): each stored and live event as an SSE frame, a stored
/// end or pause ending the stream; it stops when the server stops, the client closed or its access ended, and a pause
/// ends it.
struct AssistReader<'a> {
    send: &'a dyn Fn(String) -> bool,
    tx: &'a mpsc::Sender<Chunk>,
    shutdown: &'a tokio::sync::watch::Receiver<bool>,
    stands: &'a dyn Fn() -> Result<bool, moqui_lib::error::Error>,
    recheck: run::stream::Recheck,
}

impl run::stream::Reader for AssistReader<'_> {
    fn event(
        &mut self,
        _facade: &EntityFacade,
        seq: Option<i64>,
        event_type: &str,
        payload: &Json,
    ) -> Result<run::stream::Flow, moqui_lib::error::Error> {
        use run::stream::Flow;
        if !(self.send)(frame(seq, event_type, payload)) {
            return Ok(Flow::Gone);
        }
        Ok(if seq.is_some() && events::ends_stream(event_type, payload) {
            Flow::End
        } else {
            Flow::Wrote
        })
    }

    fn keep_alive(&mut self) -> bool {
        (self.send)(": ping\n\n".to_string())
    }

    fn stopped(&mut self) -> bool {
        *self.shutdown.borrow() || self.tx.is_closed() || !self.recheck.stands(self.stands)
    }

    fn settled(&mut self, facade: &EntityFacade, run_id: &str) -> Result<bool, moqui_lib::error::Error> {
        // a run that cannot be read ends the stream too; the client reconnects with its last id
        Ok(run::load_run(facade, run_id)
            .ok()
            .flatten()
            .is_none_or(|run| run.state.is_terminal() || run.waits_for_user()))
    }
}

/// The stream's thread: replay, then follow the hub until the run ends or pauses, the client goes away or the server
/// stops, on the run layer's replay-then-follow ([`run::stream::replay_then_follow`]). A read that fails ends the
/// stream; the client reconnects with its last id.
fn stream(
    factory: &Arc<ExecutionContextFactory>,
    run_id: &str,
    after: i64,
    tx: &mpsc::Sender<Chunk>,
    shutdown: &tokio::sync::watch::Receiver<bool>,
    stands: &dyn Fn() -> Result<bool, moqui_lib::error::Error>,
) {
    // a client that takes nothing for SEND_STALL ends the stream and gives back its slot (HL-027)
    let send = |text: String| crate::stall::send_within(tx, Ok(Bytes::from(text)), SEND_STALL).is_ok();
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    if !send("retry: 2000\n\n".to_string()) {
        return;
    }
    let mut reader = AssistReader {
        send: &send,
        tx,
        shutdown,
        stands,
        recheck: run::stream::Recheck::default(),
    };
    if let Err(error) = run::stream::replay_then_follow(factory, run_id, after, &mut reader) {
        tracing::error!("the events of agent run {run_id} could not be read: {error}");
    }
}

/// `GET /assist/runs/{runId}/events.json?after=`: `{events: [{seq, type, payload}], lastEventSeq, statusId, state}`.
pub(crate) async fn events_json(
    State(state): State<Arc<HttpState>>,
    Path(run_id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    site: RequestSite,
) -> Response {
    if let Err(response) = owner_checked(&state, &headers, &site, &run_id).await {
        return *response;
    }
    let after = after_of(&headers, &query);
    let factory = Arc::clone(&state.factory);
    let read = tokio::task::spawn_blocking(move || -> Result<Json, moqui_lib::error::Error> {
        let facade = factory
            .entity()
            .ok_or_else(|| moqui_lib::error::Error::new("the entity facade is not installed"))?;
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let stored = events::stored_after(&facade, &run_id, after, 1000)?;
        let run = run::load_run(&facade, &run_id)?;
        Ok(json!({
            "events": stored.iter().map(events::StoredEvent::to_json).collect::<Vec<_>>(),
            "lastEventSeq": stored.last().map_or(after, |event| event.seq),
            "statusId": run.as_ref().map(|run| run.state.status_id()),
            "state": run.as_ref().map(|run| run.state.wire()),
        }))
    })
    .await;
    match read {
        Ok(Ok(body)) => Response::builder()
            .status(200)
            .header("content-type", "application/json")
            .header("cache-control", "no-store")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap_or_else(|_| plain(500, "the catch-up could not be written")),
        Ok(Err(error)) => crate::http::internal_error(error.message()),
        Err(_) => plain(500, "the catch-up stopped"),
    }
}

#[cfg(test)]
#[path = "sse_tests.rs"]
mod tests;
