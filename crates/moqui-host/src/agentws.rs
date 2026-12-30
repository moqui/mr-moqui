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

//! `GET /agentws`: the Agent Code socket (plans/agent-code/09-Wire-API.md section 2) and `GET
//! /.well-known/moqui/agent-code`, its environment descriptor (section 6). This file is the transport only; the frames,
//! scopes and limits are `moqui_code::ws`.
//!
//! The socket is checked as `/termws` is: by origin, then by the session cookie or, for the Desktop and Mobile apps'
//! host, the `login_key` header (a full-account key; a scoped key is refused until the key scopes of phase P6). The
//! user needs AgentCodeUse. `?protocol=N` names the client's protocol; a different one is refused with the reason.
//!
//! Each text frame and each wake of the change feed runs on a request worker in a fresh context entered as the user,
//! as a REST call does. The server sends `{"ping":n}` every 25 seconds and closes a socket it has heard nothing from
//! for 60 seconds. The sign-in is checked again each minute, so a logout closes the socket.
//!
//! The endpoint is `<endpoint path="/agentws" enabled="..."/>` of the webroot webapp: `true`, `false`, or `dev`
//! (the default: on only on a dev instance), read on each request (`http::carried`, plans/archive/Runtime-Config.md §3.8, which
//! [`moqui_code::switched_on`] reads for the services too). While it is off the socket and the descriptor answer as a
//! path the server does not know, and as it turns off the open sockets end.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{RawQuery, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use moqui_code::scopes::Grant;
use moqui_code::ws::{
    Env, Session, FRAMES_PER_MINUTE, MAX_FRAME, MAX_SOCKETS_PER_USER, PING_SECONDS, SILENT_SECONDS,
    USER_FRAMES_PER_MINUTE,
};
use moqui_core::context::{ErrorKind, ExecutionContextFactory};
use moqui_core::user::verify_session_cookie;
use moqui_lib::sync::lock;

use crate::http::{plain, Closing, HttpState};
use crate::notws::{origin_allowed, session_cookie, session_user, take, Bucket, RequestSite};

#[path = "agentws_t3.rs"]
pub(crate) mod t3;

type CoreError = moqui_core::context::Error;

/// The open sockets of each user on this node.
fn open_sockets() -> &'static Mutex<HashMap<String, usize>> {
    static OPEN: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    OPEN.get_or_init(Mutex::default)
}

/// A user's place among [`MAX_SOCKETS_PER_USER`]; dropping it gives the place back.
struct SocketSlot {
    user_id: String,
    id: u64,
}

impl SocketSlot {
    /// A place for one more socket of `user_id`; `None` when they hold the most.
    fn take(user_id: &str) -> Option<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut open = lock(open_sockets());
        let count = open.entry(user_id.to_string()).or_default();
        if *count >= MAX_SOCKETS_PER_USER {
            return None;
        }
        *count += 1;
        Some(Self {
            user_id: user_id.to_string(),
            id: NEXT.fetch_add(1, Ordering::Relaxed),
        })
    }

    /// Whether the socket may send one more frame: its own rate and its user's over all their sockets.
    fn frame_allowed(&self) -> bool {
        static SOCKETS: OnceLock<Mutex<HashMap<u64, Bucket>>> = OnceLock::new();
        static USERS: OnceLock<Mutex<HashMap<String, Bucket>>> = OnceLock::new();
        take(SOCKETS.get_or_init(Mutex::default), &self.id, FRAMES_PER_MINUTE)
            && take(USERS.get_or_init(Mutex::default), &self.user_id, USER_FRAMES_PER_MINUTE)
    }
}

impl Drop for SocketSlot {
    fn drop(&mut self) {
        let mut open = lock(open_sockets());
        if let Some(count) = open.get_mut(&self.user_id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                open.remove(&self.user_id);
            }
        }
    }
}

/// What a socket signed in with, which it is checked again by.
#[derive(Clone)]
enum Credential {
    Session(String),
    KeyHash(String),
}

/// `GET /.well-known/moqui/agent-code`: the environment descriptor, with no user data.
pub(crate) async fn descriptor(State(state): State<Arc<HttpState>>) -> Response {
    let factory = Arc::downgrade(&state.factory);
    let found = crate::worker::on_pool(&factory, |factory| {
        let facade = factory
            .entity()
            .ok_or_else(|| CoreError::new("the entity facade is not installed"))?;
        let _authz =
            moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::disable_authz);
        moqui_code::environment::descriptor(&facade, factory.runtime_dir(), false)
            .map_err(|err| CoreError::new(err.to_string()))
    })
    .await;
    match found {
        Ok(descriptor) => (
            [
                (axum::http::header::CONTENT_TYPE, "application/json"),
                (axum::http::header::CACHE_CONTROL, "no-store"),
            ],
            descriptor.to_string(),
        )
            .into_response(),
        Err(err) if err.kind() == ErrorKind::Unavailable => state.guard.unavailable("service unavailable"),
        Err(err) => crate::http::internal_error(err.message()),
    }
}

/// The `protocol` of the query, when it is a number.
fn protocol_of(query: Option<&str>) -> Result<Option<u32>, ()> {
    let Some(value) = query
        .unwrap_or_default()
        .split('&')
        .find_map(|pair| pair.strip_prefix("protocol="))
    else {
        return Ok(None);
    };
    value.parse().map(Some).map_err(|_| ())
}

pub(crate) async fn upgrade(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    site: RequestSite,
    RawQuery(query): RawQuery,
    Closing(closing): Closing,
    State(state): State<Arc<HttpState>>,
) -> Response {
    if !origin_allowed(&state.factory, &headers, &site, "agent code") {
        return plain(403, "origin not allowed");
    }
    let Ok(protocol) = protocol_of(query.as_deref()) else {
        return plain(400, "protocol is not a number");
    };
    if let Err(reason) = moqui_code::ws::check_protocol(protocol) {
        return plain(426, &reason);
    }
    let (credential, key) = match session_cookie(&headers, site.https()) {
        Some(cookie) => match verify_session_cookie(&cookie) {
            Ok(Some(id)) if !id.is_empty() => (Credential::Session(id), None),
            Ok(_) | Err(_) => return plain(401, "unauthorized"),
        },
        None => {
            let Some(key) = headers
                .get("login_key")
                .and_then(|value| value.to_str().ok())
                .filter(|key| !key.is_empty())
                .map(str::to_string)
            else {
                return plain(401, "unauthorized");
            };
            let Ok(hash) = moqui_core::user::hash_login_key(&key) else {
                return plain(401, "unauthorized");
            };
            (Credential::KeyHash(hash), Some(key))
        }
    };
    let factory = Arc::clone(&state.factory);
    let lookup = credential.clone();
    let client = site.client_text();
    let from = client.clone();
    // the user, and whether the attempt counts as an authentication failure (a bad key, as `/notws` counts it)
    let loaded = tokio::task::spawn_blocking(move || -> Result<(Option<String>, bool), CoreError> {
        match (key, lookup) {
            (Some(key), _) => crate::notws::key_user(factory, key, from),
            (None, Credential::Session(id)) => Ok((session_user(factory, id, from)?, false)),
            (None, Credential::KeyHash(_)) => Ok((None, false)),
        }
    })
    .await;
    let loaded = loaded.map(|result| {
        result.map(|(user, failed)| {
            if failed {
                site.record_auth_failure(&state);
            }
            user
        })
    });
    let user_id = match loaded {
        Ok(Ok(Some(user_id))) => user_id,
        Ok(Ok(None)) => return plain(401, "unauthorized"),
        Ok(Err(err)) if err.kind() == ErrorKind::Unavailable => return state.guard.unavailable("service unavailable"),
        Ok(Err(err)) => return crate::http::internal_error(err.message()),
        Err(_) => return plain(500, "request worker stopped"),
    };
    let Some(slot) = SocketSlot::take(&user_id) else {
        return plain(429, "too many Agent Code sockets");
    };
    let grant = Grant {
        key_scopes: None,
        is_browser_session: matches!(credential, Credential::Session(_)),
    };
    let factory = Arc::clone(&state.factory);
    // the stop of the listener it came over closes the socket, as it does `/termws` (HL-027); the client reconnects
    let shutdown = closing;
    ws.max_message_size(MAX_FRAME).on_upgrade(move |socket| {
        run_socket(
            socket,
            factory,
            Session::new(user_id, grant),
            (credential, client),
            slot,
            false,
            shutdown,
        )
    })
}

/// What one call on the pool answers: the frames to send, or why to close.
enum Step {
    Frames(Vec<String>),
    Close(String),
}

/// Run `work` on a request worker as the socket's user, with the session's state.
async fn as_user(
    factory: &Arc<ExecutionContextFactory>,
    session: &Arc<Mutex<Session>>,
    work: impl FnOnce(&mut Session, &Env<'_>) -> Step + Send + 'static,
) -> Step {
    let session = Arc::clone(session);
    let ran = crate::worker::on_pool(&Arc::downgrade(factory), move |factory| {
        let facade = factory
            .entity()
            .ok_or_else(|| CoreError::new("the entity facade is not installed"))?;
        let runtime = factory.runtime_dir().to_path_buf();
        let mut session = session.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let user_id = session.user_id.clone();
        moqui_core::user::as_user(&user_id, || {
            let env = Env {
                facade: &facade,
                runtime: &runtime,
            };
            if session.is_t3() && !matches!(moqui_core::user::has_permission(moqui_code::USE_PERMISSION), Ok(true)) {
                return Step::Close("permission denied".into());
            }
            work(&mut session, &env)
        })
        .ok_or_else(|| CoreError::new("the user is not found or their account is closed"))
    })
    .await;
    match ran {
        Ok(step) => step,
        Err(err) => {
            tracing::warn!("Agent Code socket call failed: {err}");
            Step::Close("server error".to_string())
        }
    }
}

/// Whether the socket's user is still signed in. A busy pool or a failed read is not a logout.
async fn still_signed_in(
    factory: &Arc<ExecutionContextFactory>,
    (credential, client): &mut (Credential, String),
    user_id: &str,
) -> bool {
    let client = client.clone();
    // a re-authentication gives the session a new id, which the socket stands on from then
    if let Credential::Session(id) = credential {
        *id = moqui_core::user::session::current_id(factory, id);
    }
    let current = match credential.clone() {
        Credential::KeyHash(hash) => {
            crate::worker::on_pool(&Arc::downgrade(factory), move |_| {
                crate::notws::key_user_of(&hash, &client)
            })
            .await
        }
        Credential::Session(id) => {
            let factory = Arc::clone(factory);
            match tokio::task::spawn_blocking(move || session_user(factory, id, client)).await {
                Ok(result) => result,
                Err(_) => return true,
            }
        }
    };
    match current {
        Ok(current) => current.as_deref() == Some(user_id),
        Err(_) => true,
    }
}

/// Whether the socket's user may still use Agent Code (ASVS 8.3.2): each call asks for its permission, but an open stream
/// goes on by itself. A busy pool or a failed read changes nothing.
async fn still_permitted(factory: &Arc<ExecutionContextFactory>, user_id: &str) -> bool {
    let user_id = user_id.to_string();
    crate::worker::on_pool(&Arc::downgrade(factory), move |_| {
        moqui_core::user::user_has_permission(&user_id, moqui_code::USE_PERMISSION)
    })
    .await
    .unwrap_or(true)
}

/// Why a user without the permission is closed out, at the hello and later.
fn needs_permission() -> String {
    format!("this needs permission {}", moqui_code::USE_PERMISSION)
}

/// A close's code by its reason: going away (1001) as the server stops, an internal error (1011) for a server error, so
/// a client tries again rather than takes it as a refusal, and a policy violation (1008) for a refusal.
fn close_code(reason: &str) -> u16 {
    match reason {
        "server stopping" => 1001,
        "server error" => 1011,
        _ => 1008,
    }
}

async fn close(socket: &mut WebSocket, code: u16, reason: &str) {
    let mut end = reason.len().min(123);
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    let _ = crate::notws::send_within(
        socket,
        Message::Close(Some(CloseFrame {
            code,
            reason: reason[..end].into(),
        })),
    )
    .await;
}

/// Send `frames`; false when the peer stopped taking them.
// T3 marks each continued frame with the ASCII record separator. Split at UTF-8 boundaries.
fn parts(frame: String, split: bool) -> Vec<String> {
    const PIECE: usize = 48 * 1024;
    if !split || frame.len() <= PIECE {
        return vec![frame];
    }
    let mut tail = frame.as_str();
    let mut result = Vec::new();
    while tail.len() > PIECE {
        let n = tail.floor_char_boundary(PIECE - 1);
        result.push(format!("\u{1e}{}", &tail[..n]));
        tail = &tail[n..];
    }
    result.push(tail.to_string());
    result
}

async fn send_all(socket: &mut WebSocket, frames: Vec<String>, split: bool) -> bool {
    for frame in frames.into_iter().flat_map(|f| parts(f, split)) {
        if !crate::notws::send_within(socket, Message::Text(frame.into())).await {
            return false;
        }
    }
    true
}

async fn run_socket(
    mut socket: WebSocket,
    factory: Arc<ExecutionContextFactory>,
    session: Session,
    mut opened_with: (Credential, String),
    slot: SocketSlot,
    split: bool,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    let user_id = session.user_id.clone();
    let stock = session.is_t3();
    let session = Arc::new(Mutex::new(session));
    let wakes = Arc::new(tokio::sync::Notify::new());
    let notify = Arc::clone(&wakes);
    // held for the socket's life; the feed keeps it weakly
    let waker: Arc<dyn Fn() + Send + Sync> = Arc::new(move || notify.notify_one());
    let hello = {
        let waker = Arc::clone(&waker);
        as_user(&factory, &session, move |session, env| {
            // a check that fails is a server error, not a refusal: told apart, so a user who has the permission is
            // never told they lack it
            match moqui_core::user::has_permission(moqui_code::USE_PERMISSION) {
                Ok(true) => {}
                Ok(false) => return Step::Close(needs_permission()),
                Err(err) => {
                    tracing::warn!("Agent Code socket: {} not checked: {err}", moqui_code::USE_PERMISSION);
                    return Step::Close("server error".to_string());
                }
            }
            moqui_code::change::on_change(env.facade, &waker);
            if stock {
                return Step::Frames(Vec::new());
            }
            match session.hello(env) {
                Ok(frame) => Step::Frames(vec![frame]),
                Err(err) => {
                    tracing::warn!("Agent Code hello failed: {err}");
                    Step::Close("server error".to_string())
                }
            }
        })
        .await
    };
    match hello {
        Step::Frames(frames) => {
            if !send_all(&mut socket, frames, split).await {
                return;
            }
        }
        Step::Close(reason) => {
            close(&mut socket, close_code(&reason), &reason).await;
            return;
        }
    }
    let mut ping = tokio::time::interval(Duration::from_secs(PING_SECONDS));
    ping.tick().await;
    let mut session_check = tokio::time::interval(crate::recheck::every());
    session_check.tick().await;
    let mut heard = Instant::now();
    let mut pings: u64 = 0;
    loop {
        let step = tokio::select! {
            received = socket.recv() => {
                let Some(Ok(message)) = received else { return };
                heard = Instant::now();
                match message {
                    Message::Text(text) if !slot.frame_allowed() => {
                        if stock {
                            Step::Close("rate limited".into())
                        } else {
                            Step::Frames(vec![moqui_code::ws::rate_limited(text.as_str())])
                        }
                    }
                    Message::Text(text) => {
                        let text = text.to_string();
                        as_user(&factory, &session, move |session, env| Step::Frames(session.on_text(env, &text))).await
                    }
                    Message::Close(_) => return,
                    Message::Binary(_) => Step::Close("binary frames are not used".to_string()),
                    Message::Ping(_) | Message::Pong(_) => continue,
                }
            }
            () = wakes.notified() => {
                as_user(&factory, &session, |session, env| Step::Frames(session.on_wake(env))).await
            }
            _ = ping.tick() => {
                if heard.elapsed() > Duration::from_secs(SILENT_SECONDS) {
                    Step::Close("no frames for 60 seconds".to_string())
                } else if stock {
                    if !crate::notws::send_within(&mut socket, Message::Ping(Default::default())).await {
                        return;
                    }
                    if session.try_lock().is_ok_and(|session| session.stream_count() == 0) {
                        continue;
                    }
                    as_user(&factory, &session, |session, env| Step::Frames(session.on_wake(env))).await
                } else {
                    pings += 1;
                    let ping = serde_json::json!({"ping": pings}).to_string();
                    // another node's commits wake no one here: the ping reads the feed of the open streams too
                    // (moqui_code::change), so they arrive within PING_SECONDS; a session busy on a call counts as open
                    let streams = session.try_lock().map_or(true, |session| session.stream_count() > 0);
                    if streams {
                        match as_user(&factory, &session, |session, env| Step::Frames(session.on_wake(env))).await {
                            Step::Frames(mut frames) => {
                                frames.insert(0, ping);
                                Step::Frames(frames)
                            }
                            close @ Step::Close(_) => close,
                        }
                    } else {
                        Step::Frames(vec![ping])
                    }
                }
            }
            _ = session_check.tick() => {
                if !still_signed_in(&factory, &mut opened_with, &user_id).await {
                    Step::Close("signed out".to_string())
                } else if !still_permitted(&factory, &user_id).await {
                    Step::Close(needs_permission())
                } else {
                    continue;
                }
            }
            // the guard of wait_for is not Send: drop it inside the arm's own future
            () = async { let _ = shutdown.wait_for(|stopped| *stopped).await; } => Step::Close("server stopping".to_string()),
        };
        match step {
            Step::Frames(frames) => {
                if !send_all(&mut socket, frames, split).await {
                    return;
                }
            }
            Step::Close(reason) => {
                close(&mut socket, close_code(&reason), &reason).await;
                return;
            }
        }
    }
}

#[cfg(test)]
#[path = "agentws_tests.rs"]
mod tests;
