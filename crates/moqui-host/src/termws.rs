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

//! `GET /termws`: the terminal client in the browser (plans/archive/Screen-TUI-Impl.md 4.4), for the Terminal screen's
//! xterm.js (`/qapps/Terminal`). The socket is checked as `/notws` checks it, by origin and session cookie, and the
//! session runs as that user ([`crate::term`]), as `apps` does over SSH, with no permission of its own: every screen is
//! still checked as the user. An account from outside gets no socket (403).
//!
//! Binary messages are the terminal's bytes, both ways. A text message from the page is JSON control, of which there is
//! one, `{"type":"resize","cols":N,"rows":N}`; the session starts on the first. The server ends the socket with a close
//! frame whose reason the page shows: a refusal (the session limits), a timeout, the user logged out, the server
//! stopping. The HTTP session is checked again each minute, so a logout closes the terminal too.
//!
//! `?session=<id>` attaches to a kept session the Terminal screen opened (plans/archive/Terminal-Fancy.md §5.3), one of
//! the cookie's user's own: the first message is `{"type":"attach","cols","rows","have","ticket"}`, with how many of the
//! session's bytes the page already drew and, from a program signed in by a device key, its ticket of a recent sign-in
//! (never in the address, which logs and proxies keep; ASVS 14.2.1), and the server answers `{"type":"attached",...}`,
//! then the bytes, `state` changes and `ended`. The page acknowledges what it drew (`{"type":"ack","count"}`). The
//! socket closing leaves the session; a logout closes the socket and leaves it too (D2). Input on the socket counts as
//! use of the HTTP session.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, FromRequestParts, RawQuery, State};
use axum::http::request::Parts;
use axum::http::HeaderMap;
use axum::response::Response;
use moqui_core::context::{ErrorKind, ExecutionContext, ExecutionContextFactory};
use moqui_core::user::verify_session_cookie;
use moqui_core::web::RequestVia;
use moqui_lib::object::Value;
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::http::{plain, Closing, HttpState, OnListener};
use crate::notws::{origin_allowed, session_cookie, session_user, RequestSite};
use crate::term::access::{self, Facts, Refusal};
use crate::term::registry::Registry;
use crate::term::session::{Account, Kind, Out};
use crate::term::{Sessions, Start, Terminal, Who};

type CoreError = moqui_core::context::Error;

/// Set to `/termws` while this server serves the socket; the shell (`qapps.xml`) offers the Terminal UI when it is.
pub(crate) const ENDPOINT_PROPERTY: &str = "webapp_terminal_endpoint";

/// A ping goes out this often, so a dead peer is noticed and proxies keep the connection.
const PING_EVERY: Duration = Duration::from_secs(30);
/// How long the page has to send its first size.
const FIRST_SIZE_WAIT: Duration = Duration::from_secs(30);
/// The pipe between the socket and the session, each way. A paste larger than this waits for the session to read it.
const PIPE: usize = 1 << 20;

/// What the upgrade request says about where it came from, for a command or host session
/// (plans/archive/Terminal-Fancy.md §8.2), and the listener it came over (`OnListener`), which a session of its own
/// says its calls came over (plans/archive/Runtime-Config.md §3.6).
pub(crate) struct UpgradeFacts(Facts, Option<&'static str>);

impl FromRequestParts<Arc<HttpState>> for UpgradeFacts {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &Arc<HttpState>) -> Result<Self, Self::Rejection> {
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|info| info.0.ip());
        let via = parts.extensions.get::<RequestVia>().copied().unwrap_or_default();
        let https = parts.extensions.get::<crate::http::HttpsRequest>().is_some();
        let conf = state.guard.conf();
        let addressing = conf.addressing();
        let client_ip = peer
            .map(|peer| state.guard.client_of(peer, &parts.headers).to_string())
            .unwrap_or_default();
        let headers = &parts.headers;
        let listener = parts.extensions.get::<OnListener>().map(|on| on.name);
        Ok(Self(
            Facts::of(peer, via, https, addressing.header(), client_ip, |name| {
                let value = headers.get(name)?;
                // a forwarding header that is not ASCII is still there: the request came through a proxy
                let forwarding = moqui_core::web::address::is_forwarding(name, addressing.header());
                value.to_str().ok().or_else(|| forwarding.then_some("?"))
            }),
            listener,
        ))
    }
}

pub(crate) async fn upgrade(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    site: RequestSite,
    UpgradeFacts(facts, listener): UpgradeFacts,
    RawQuery(query): RawQuery,
    Closing(closing): Closing,
    State(state): State<Arc<HttpState>>,
) -> Response {
    let session = query.as_deref().and_then(session_of);
    if !origin_allowed(&state.factory, &headers, &site, "terminal") {
        return plain(403, "origin not allowed");
    }
    // a browser has its session cookie; the Desktop and Mobile apps' host has the device's login key, and no session
    // (§12): a key socket is rechecked by its key, and a command or host session through it takes a ticket for the
    // recent sign-in
    let (session_id, key_hash, key) = match session_cookie(&headers, site.https()) {
        Some(cookie) => match verify_session_cookie(&cookie) {
            Ok(Some(id)) if !id.is_empty() => (id, None, None),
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
            (String::new(), Some(hash), Some(key))
        }
    };
    let factory = Arc::clone(&state.factory);
    let lookup_id = session_id.clone();
    let client = site.client_text();
    // the user, and whether the attempt counts as an authentication failure (a bad key, as `/notws` counts it)
    let loaded = tokio::task::spawn_blocking(move || -> Result<(Option<(String, String)>, bool), CoreError> {
        let (user_id, failed) = match key {
            Some(key) => crate::notws::key_user(Arc::clone(&factory), key, client)?,
            None => (session_user(Arc::clone(&factory), lookup_id, client)?, false),
        };
        let Some(user_id) = user_id else {
            return Ok((None, failed));
        };
        Ok((
            username_of(&factory, &user_id)?.map(|username| (user_id, username)),
            failed,
        ))
    })
    .await;
    let loaded = loaded.map(|result| {
        result.map(|(found, failed)| {
            if failed {
                site.record_auth_failure(&state);
            }
            found
        })
    });
    let (user_id, username) = match loaded {
        Ok(Ok(Some(found))) => found,
        Ok(Ok(None)) => return plain(401, "unauthorized"),
        Ok(Err(err)) if err.kind() == ErrorKind::Unavailable => return state.guard.unavailable("service unavailable"),
        Ok(Err(err)) => return crate::http::internal_error(err.message()),
        Err(_) => return plain(500, "request worker stopped"),
    };
    // whatever the socket is for, a session of its own, one it attaches to or one shared with the user
    if crate::term::refused_to(&Arc::downgrade(&state.factory), &user_id).await {
        tracing::info!("browser terminal of {username} refused: the account is one from outside");
        return plain(403, crate::term::NOT_OPEN);
    }
    // the socket closes with the listener it came over, or with the process when it came over none
    let factory = Arc::clone(&state.factory);
    ws.max_message_size(MAX_MESSAGE).on_upgrade(move |socket| {
        run_socket(
            socket,
            Opened {
                factory,
                session_id,
                user_id,
                username,
                session,
                facts,
                key_hash,
                observe: query
                    .as_deref()
                    .and_then(|query| query_value(query, "observe"))
                    .as_deref()
                    == Some("1"),
                listener,
            },
            closing,
        )
    })
}

/// The largest message a terminal's window may send (SEC-FIL-201): keys, a resize, or a piece of a paste, which the
/// page sends in pieces of 256 KiB (WebrootTerminal.js `send`). A larger one closes the socket.
const MAX_MESSAGE: usize = 1024 * 1024;

/// The `session` of the query: a kept session's id, URL-safe characters only.
fn session_of(query: &str) -> Option<String> {
    query_value(query, "session")
}

/// A value of the query, URL-safe characters only.
fn query_value(query: &str, name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(prefix.as_str()))
        .filter(|id| !id.is_empty() && id.len() <= 64)
        .filter(|id| {
            id.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        })
        .map(str::to_string)
}

/// The username of `user_id`, read on the request pool with authz off.
fn username_of(factory: &Arc<ExecutionContextFactory>, user_id: &str) -> Result<Option<String>, CoreError> {
    let owner = Arc::clone(factory);
    let looked = Arc::clone(factory);
    let user_id = user_id.to_string();
    let rx = factory.request_pool().try_submit(owner, move || {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz)
            .ok_or_else(|| CoreError::new("no execution context is entered"))?;
        let facade = looked
            .entity()
            .ok_or_else(|| CoreError::new("the entity facade is not installed"))?;
        let row = facade
            .find("moqui.security.UserAccount")?
            .eq("userId", Value::string(&user_id))
            .one()?;
        Ok(row.and_then(|row| {
            row.get("username")
                .map(moqui_lib::object::to_plain_string)
                .filter(|username| !username.is_empty())
        }))
    })?;
    match rx.recv() {
        Ok(result) => result,
        Err(_) => Err(CoreError::new("request worker stopped")),
    }
}

/// Who opened a socket.
struct Opened {
    factory: Arc<ExecutionContextFactory>,
    session_id: String,
    user_id: String,
    username: String,
    /// The kept session to attach to; none runs one that ends with the socket.
    session: Option<String>,
    /// Where the socket came from, for a command or host session.
    facts: Facts,
    /// The hash of the device key the socket signed in with, which it is rechecked by; none for a session cookie's.
    key_hash: Option<String>,
    /// `observe=1`: to watch the session, not type in it (plans/archive/Terminal-Fancy2.md §4.4).
    observe: bool,
    /// The listener the upgrade request came over (`OnListener`), which a session of its own says its calls came over
    /// (plans/archive/Runtime-Config.md §3.6).
    listener: Option<&'static str>,
}

/// What a socket's sign-in is rechecked by.
struct SignIn {
    factory: Arc<ExecutionContextFactory>,
    session_id: String,
    user_id: String,
    key_hash: Option<String>,
    /// The address the socket came from.
    client: String,
}

impl SignIn {
    /// Whether the socket's user is still signed in: its HTTP session's user, or its device key's.
    async fn still_signed_in(&mut self) -> bool {
        // a re-authentication gives the session a new id, which the socket stands on from then
        self.session_id = moqui_core::user::session::current_id(&self.factory, &self.session_id);
        let client = self.client.clone();
        let current = match &self.key_hash {
            Some(hash) => {
                let hash = hash.clone();
                crate::worker::on_pool(&Arc::downgrade(&self.factory), move |_| {
                    crate::notws::key_user_of(&hash, &client)
                })
                .await
            }
            None => {
                let lookup = (Arc::clone(&self.factory), self.session_id.clone());
                match tokio::task::spawn_blocking(move || session_user(lookup.0, lookup.1, client)).await {
                    Ok(result) => result,
                    Err(_) => return true,
                }
            }
        };
        // a pool that is busy or a read that fails is not a logout; only another user, or none, is
        match current {
            Ok(current) => current.as_deref() == Some(self.user_id.as_str()),
            Err(_) => true,
        }
    }

    /// Whether the socket's user may still type in an open session of `kind` ([`access::still_open_to`]); a busy pool or a
    /// failed read changes nothing.
    async fn still_permitted(&self, kind: Kind) -> bool {
        let user_id = self.user_id.clone();
        crate::worker::on_pool(&Arc::downgrade(&self.factory), move |factory| {
            access::still_open_to(factory, kind, &user_id)
        })
        .await
        .unwrap_or(true)
    }
}

/// A resize message: `{"type":"resize","cols":N,"rows":N}`, at least 20 by 10 and at most 500 by 500.
fn parse_resize(text: &str) -> Option<(u16, u16)> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    if value.get("type")?.as_str()? != "resize" {
        return None;
    }
    let dimension = |name: &str, least: u16| {
        let number = u16::try_from(value.get(name)?.as_u64()?).ok()?;
        Some(number.clamp(least, if name == "cols" { 1000 } else { 500 }))
    };
    Some((dimension("cols", 20)?, dimension("rows", 10)?))
}

async fn close(socket: &mut WebSocket, reason: &str) {
    // A close reason is at most 123 bytes.
    let mut end = reason.len().min(123);
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    let _ = crate::notws::send_within(
        socket,
        Message::Close(Some(CloseFrame {
            code: 1000,
            reason: reason[..end].into(),
        })),
    )
    .await;
}

/// Who attaches, and what shows their sign-in is recent.
struct Attach<'a> {
    session_id: &'a str,
    /// By a device key: no HTTP session keeps a sign-in, so only a ticket shows a recent one (§12).
    by_key: bool,
    ticket: &'a str,
    user: &'a Account,
    /// The window only watches (plans/archive/Terminal-Fancy2.md §4.4).
    viewer: bool,
}

/// May the user attach to a session of `kind` from where `facts` say: their permission, and from anywhere but this
/// machine a recent sign-in, read on the request pool with their HTTP session bound, or a ticket of
/// `confirm#TerminalUser`.
async fn may_attach(
    factory: &Arc<ExecutionContextFactory>,
    attach: &Attach<'_>,
    kind: Kind,
    facts: Facts,
) -> Result<(), Refusal> {
    let viewer = attach.viewer;
    let session_id = attach.session_id.to_string();
    let (by_key, ticket, user) = (attach.by_key, attach.ticket.to_string(), attach.user.clone());
    let https = facts.https;
    let registry = Registry::of(factory);
    let checked = crate::worker::on_pool(&Arc::downgrade(factory), move |factory| {
        let strong = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
            .ok_or_else(|| CoreError::new("no execution context is entered"))?;
        let _bound = if by_key {
            user.log_in()?;
            None
        } else {
            Some(moqui_core::user::session::bind_id(&strong, Some(&session_id), https)?)
        };
        // a window that only watches needs the place's rules, not the kind's permission, which is for typing (D3)
        let permitted = |permission: &str| viewer || moqui_core::user::has_permission(permission).unwrap_or(false);
        let recent = |millis: i64| {
            (!by_key && moqui_core::user::recent_auth(millis)) || registry.ticket_holds(&ticket, &user.id, millis)
        };
        let checked = access::check(access::Switches::of(factory), kind, &facts, &permitted, &recent);
        if viewer {
            return Ok(checked);
        }
        Ok(checked.and_then(|()| access::check_opened(kind, &facts, &recent)))
    })
    .await;
    checked.unwrap_or(Err(Refusal::NotAvailable))
}

/// An attach message: `{"type":"attach","cols","rows","have"}`, or a first `resize`, taken as an attach of a page that
/// drew nothing.
fn parse_attach(text: &str) -> Option<AttachAsk> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let kind = value.get("type")?.as_str()?;
    if kind != "attach" && kind != "resize" {
        return None;
    }
    let dimension = |name: &str, least: u16| {
        let number = u16::try_from(value.get(name)?.as_u64()?).ok()?;
        Some(number.clamp(least, if name == "cols" { 1000 } else { 500 }))
    };
    Some(AttachAsk {
        cols: dimension("cols", 20)?,
        rows: dimension("rows", 10)?,
        have: value.get("have").and_then(serde_json::Value::as_u64),
        restart: value
            .get("restart")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        max_history: value.get("maxHistory").and_then(serde_json::Value::as_u64),
        ticket: value
            .get("ticket")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string(),
    })
}

/// An attach: the page's size and what it drew; for a thread terminal (plans/archive/Terminal-Fancy2.md §4.7) whether to start
/// an ended one again, and the most history it wants replayed; a ticket of a recent sign-in, from `confirm#TerminalUser`.
#[derive(Debug, PartialEq, Eq)]
struct AttachAsk {
    cols: u16,
    rows: u16,
    have: Option<u64>,
    restart: bool,
    max_history: Option<u64>,
    ticket: String,
}

/// Whether the page looks at the session: `{"type":"view","visible":true}`.
fn parse_view(text: &str) -> Option<bool> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    (value.get("type")?.as_str()? == "view").then(|| value.get("visible")?.as_bool())?
}

/// An acknowledgement: `{"type":"ack","count":N}`.
fn parse_ack(text: &str) -> Option<u64> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    (value.get("type")?.as_str()? == "ack").then(|| value.get("count")?.as_u64())?
}

/// The page's first message within [`FIRST_SIZE_WAIT`], read by `parse`; `Err` when the server stopped first.
async fn first_message<T>(
    socket: &mut WebSocket,
    shutdown: &mut tokio::sync::watch::Receiver<bool>,
    parse: impl Fn(&str) -> Option<T>,
) -> Result<Option<T>, ()> {
    tokio::select! {
        first = tokio::time::timeout(FIRST_SIZE_WAIT, async {
            loop {
                match socket.recv().await {
                    Some(Ok(Message::Text(text))) => {
                        if let Some(first) = parse(&text) {
                            return Some(first);
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return None,
                    Some(Ok(_)) => {}
                }
            }
        }) => Ok(first.ok().flatten()),
        _ = shutdown.wait_for(|stopped| *stopped) => Err(()),
    }
}

async fn run_socket(socket: WebSocket, opened: Opened, shutdown: tokio::sync::watch::Receiver<bool>) {
    if opened.session.is_some() {
        run_attached(socket, opened, shutdown).await;
    } else {
        run_ephemeral(socket, opened, shutdown).await;
    }
}

/// A socket on a kept session: attached until the page leaves, the session ends, another page takes it, the user logs
/// out or the server stops.
async fn run_attached(mut socket: WebSocket, opened: Opened, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    let Opened {
        factory,
        session_id,
        user_id,
        username,
        session,
        facts,
        key_hash,
        observe,
        listener,
    } = opened;
    let by_key = key_hash.is_some();
    let user = Account {
        id: user_id.clone(),
        name: username,
        // a session's cookie, a signed-in session's key or a device's: whole sign-ins
        scope: None,
    };
    let mut sign_in = SignIn {
        factory: Arc::clone(&factory),
        session_id: session_id.clone(),
        user_id,
        key_hash,
        client: facts.client_ip.clone(),
    };
    let id = session.unwrap_or_default();
    let label = format!("browser terminal {id} of {}", user.name);
    // a session the holder kept from the server before is found once it is taken back
    #[cfg(all(feature = "devtools", unix))]
    if Registry::of(&factory).find_for(&id, &user.id).is_none() {
        let holder = crate::term::held::Holder::of(&factory);
        holder.adopt(Arc::downgrade(&factory)).await;
    }
    // Another user's id answers as one that does not exist, unless the owner shared it with this user (§4.4).
    let Some((kept, may_type)) = Registry::of(&factory).find_for(&id, &user.id) else {
        close(&mut socket, "no such terminal session").await;
        return;
    };
    // a share that does not let the user type watches; an apps session, with no ring, cannot be watched
    let viewer = observe || !may_type;
    if viewer && kept.kind == Kind::Apps {
        close(&mut socket, "no such terminal session").await;
        return;
    }
    #[cfg(all(feature = "devtools", unix))]
    let facts_for_restart = facts.clone();
    let first = match first_message(&mut socket, &mut shutdown, parse_attach).await {
        Ok(Some(first)) => first,
        Ok(None) => {
            tracing::debug!("{label}: the page sent no attach");
            return;
        }
        Err(()) => {
            close(&mut socket, "the server is stopping").await;
            return;
        }
    };
    let AttachAsk {
        cols,
        rows,
        have,
        restart,
        max_history,
        ticket,
    } = first;
    // the owner may have made the share one to watch while the page took its time
    let viewer = viewer || !kept.may_type(&user.id);
    // an attach to a running command line or shell is worth as much as a new one: asked again (§8.2)
    if kept.kind != Kind::Apps {
        let attach = Attach {
            session_id: &session_id,
            by_key,
            ticket: &ticket,
            user: &user,
            viewer,
        };
        if let Err(refusal) = may_attach(&factory, &attach, kept.kind, facts).await {
            tracing::info!("{label}: attach refused: {refusal:?}");
            close(&mut socket, refusal.code()).await;
            return;
        }
    }
    // a thread terminal whose program ended, asked to start again: under the same id, its history first (§4.7)
    #[cfg(all(feature = "devtools", unix))]
    let kept = if restart && kept.kind == Kind::Thread && kept.info().ended.is_some() && !viewer {
        let (id, user, facts) = (id.clone(), user.clone(), facts_for_restart.clone());
        let restarted = crate::worker::on_pool(&Arc::downgrade(&factory), move |factory| {
            user.log_in()?;
            let strong = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
                .ok_or_else(|| CoreError::new("no execution context is entered"))?;
            let registry = Registry::of(factory);
            Ok(crate::term::thread::restart(&strong, &registry, &user, &id, &facts))
        })
        .await;
        match restarted {
            Ok(Ok(session)) => {
                let _ = crate::notws::send_within(&mut socket, Message::Text(r#"{"type":"restarted"}"#.into())).await;
                session
            }
            Ok(Err((_, why))) => {
                close(&mut socket, &why).await;
                return;
            }
            Err(err) => {
                close(&mut socket, err.message()).await;
                return;
            }
        }
    } else {
        kept
    };
    #[cfg(not(all(feature = "devtools", unix)))]
    let _ = restart;
    // its calls came over this page's listener from now on, until another page that types attaches (a window that only
    // watches makes no calls of the session's, plans/archive/Terminal-Fancy2.md §4.4)
    if !viewer {
        kept.origin.set(listener);
    }
    let joining = crate::term::session::Joining {
        observe: viewer,
        user: user.clone(),
        max_history,
    };
    let Some(attached) = kept.attach_as(have, cols, rows, joining).await else {
        close(&mut socket, "the session ended").await;
        return;
    };
    let client = attached.client;
    let mut viewer = attached.viewer;
    let mut out = attached.out;
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.tick().await;
    let mut check = tokio::time::interval(crate::recheck::every());
    check.tick().await;
    let mut typed = false;
    let mut reason = String::new();
    loop {
        tokio::select! {
            biased;
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    reason = "the server is stopping".to_string();
                    break;
                }
            }
            next = out.recv() => match next {
                Some(Out::Bytes(bytes)) => {
                    if !crate::notws::send_within(&mut socket, Message::Binary(bytes.into())).await {
                        break;
                    }
                }
                Some(Out::Text(text)) => {
                    if !crate::notws::send_within(&mut socket, Message::Text(text.into())).await {
                        break;
                    }
                }
                Some(Out::Close(why)) => {
                    reason = why;
                    break;
                }
                // another window took it (D7), when the page offers Take it back, or its share is one to watch now
                Some(Out::Watch(why)) => {
                    viewer = true;
                    let role = serde_json::json!({"type": "role", "viewer": true, "reason": why});
                    if !crate::notws::send_within(&mut socket, Message::Text(role.to_string().into())).await {
                        break;
                    }
                }
                None => {
                    reason = "the window fell behind".to_string();
                    break;
                }
            },
            incoming = socket.recv() => match incoming {
                // what a watching window types is dropped
                Some(Ok(Message::Binary(_))) if viewer => {}
                Some(Ok(Message::Binary(bytes))) => {
                    typed = true;
                    if !kept.write(&user.id, bytes.to_vec()).await {
                        // the program no longer reads: its end comes through `out`
                    }
                }
                Some(Ok(Message::Text(text))) => {
                    if let Some(count) = parse_ack(&text) {
                        kept.ack(client, count).await;
                    } else if let Some(visible) = parse_view(&text) {
                        kept.view(client, visible).await;
                    } else if let Some((cols, rows)) = parse_resize(&text) {
                        kept.resize(client, cols, rows).await;
                    }
                }
                Some(Ok(Message::Ping(payload))) => {
                    let _ = crate::notws::send_within(&mut socket, Message::Pong(payload)).await;
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
            _ = ping.tick() => {
                if !crate::notws::send_within(&mut socket, Message::Ping(Vec::new().into())).await {
                    break;
                }
            }
            _ = check.tick() => {
                if !sign_in.still_signed_in().await {
                    tracing::info!("{label} closed: its sign-in ended; the session is kept");
                    reason = if by_key { "authentication is no longer valid" } else { "logged out" }.to_string();
                    break;
                }
                // a window that only watches too: the terminal is not open to an account from outside at all
                if crate::term::now_outside(&Arc::downgrade(&factory), &user.id).await {
                    tracing::info!("{label} closed: its account is one from outside now; the session is kept");
                    reason = crate::term::NOT_OPEN.to_string();
                    break;
                }
                // a window that only watches needs no permission of the kind, as when it attached (`may_attach`)
                if !viewer && kept.kind != Kind::Apps && !sign_in.still_permitted(kept.kind).await {
                    tracing::info!("{label} closed: its user may no longer open it; the session is kept");
                    reason = Refusal::NotAvailable.code().to_string();
                    break;
                }
                // Typing is use: a developer in a terminal all afternoon is not logged out for it (§5.2).
                if std::mem::take(&mut typed) && !by_key {
                    moqui_core::user::session::note_use(&factory, &sign_in.session_id);
                }
            }
        }
    }
    kept.detach(client).await;
    if reason.is_empty() {
        return;
    }
    close(&mut socket, &reason).await;
}

/// A socket with its own session, today's terminal: the session ends with the socket.
async fn run_ephemeral(mut socket: WebSocket, opened: Opened, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    let Opened {
        factory,
        session_id,
        user_id,
        username,
        key_hash,
        listener,
        facts,
        ..
    } = opened;
    let by_key = key_hash.is_some();
    let user = Account {
        id: user_id.clone(),
        name: username,
        // a session's cookie, a signed-in session's key or a device's: whole sign-ins
        scope: None,
    };
    let mut sign_in = SignIn {
        factory: Arc::clone(&factory),
        session_id,
        user_id,
        key_hash,
        client: facts.client_ip.clone(),
    };
    let label = format!("browser terminal of {}", user.name);
    // The session starts at the page's first size.
    // A stop does not wait for the page's size either: the HTTP listener's drain waits for this socket (HL-027).
    let first = match first_message(&mut socket, &mut shutdown, parse_resize).await {
        Ok(Some(first)) => first,
        Ok(None) => {
            tracing::debug!("{label}: the page sent no size");
            return;
        }
        Err(()) => {
            close(&mut socket, "the server is stopping").await;
            return;
        }
    };
    let (size, sized) = tokio::sync::watch::channel(first);
    let (ours, mut theirs) = tokio::io::duplex(PIPE);
    let (mut from_session, mut to_session) = tokio::io::split(ours);
    let mut start = Start {
        factory: Arc::downgrade(&factory),
        sessions: Sessions::of(&factory),
        who: Who::User(user),
        terminal: Terminal {
            term: "xterm-256color".to_string(),
            env: BTreeMap::from([
                ("COLORTERM".to_string(), "truecolor".to_string()),
                ("LANG".to_string(), "C.UTF-8".to_string()),
            ]),
        },
        size: sized,
        label: label.clone(),
        // The user logged in over HTTP, so this session has no login dialog to check an address for.
        client_ip: String::new(),
        via_edge: false,
        admission: crate::term::Admission::Take,
        redraw: None,
        window: None,
        listener: crate::term::Origin::of(listener),
    };
    let session = tokio::spawn(async move { crate::term::serve(&mut theirs, &mut start).await });
    let mut buffer = vec![0u8; 64 * 1024];
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.tick().await;
    let mut check = tokio::time::interval(crate::recheck::every());
    check.tick().await;
    let mut reason: Option<String> = None;
    // Until the page closes, input goes to the session; after, the session's output is still read to its end.
    let mut open = true;
    loop {
        tokio::select! {
            biased;
            changed = shutdown.changed(), if open => {
                if changed.is_err() || *shutdown.borrow() {
                    reason = Some("the server is stopping".to_string());
                    open = false;
                    let _ = to_session.shutdown().await;
                }
            }
            read = from_session.read(&mut buffer) => match read {
                // The session ended and closed its end of the pipe.
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    if open && !crate::notws::send_within(&mut socket, Message::Binary(buffer[..read].to_vec().into())).await {
                        open = false;
                        let _ = to_session.shutdown().await;
                    }
                }
            },
            incoming = socket.recv(), if open => match incoming {
                Some(Ok(Message::Binary(bytes))) => {
                    if to_session.write_all(&bytes).await.is_err() {
                        open = false;
                    }
                }
                Some(Ok(Message::Text(text))) => {
                    if let Some(columns_rows) = parse_resize(&text) {
                        size.send_replace(columns_rows);
                    }
                }
                Some(Ok(Message::Ping(payload))) => {
                    let _ = crate::notws::send_within(&mut socket, Message::Pong(payload)).await;
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => {
                    open = false;
                    let _ = to_session.shutdown().await;
                }
                Some(Ok(_)) => {}
            },
            _ = ping.tick(), if open => {
                if !crate::notws::send_within(&mut socket, Message::Ping(Vec::new().into())).await {
                    open = false;
                    let _ = to_session.shutdown().await;
                }
            }
            _ = check.tick(), if open => {
                if !sign_in.still_signed_in().await {
                    tracing::info!("{label} closed: its sign-in ended");
                    reason = Some(if by_key { "authentication is no longer valid" } else { "logged out" }.to_string());
                    open = false;
                    let _ = to_session.shutdown().await;
                }
            }
        }
    }
    let ended = session.await.ok();
    let note = reason.or_else(|| ended.and_then(|ended| ended.note));
    close(&mut socket, note.as_deref().unwrap_or("the session ended")).await;
}

#[cfg(test)]
mod tests {
    use super::{parse_ack, parse_attach, parse_resize, parse_view, session_of};

    #[test]
    fn a_resize_is_read_and_bounded() {
        assert_eq!(
            parse_resize(r#"{"type":"resize","cols":132,"rows":43}"#),
            Some((132, 43))
        );
        assert_eq!(
            parse_resize(r#"{"type":"resize","cols":2,"rows":9000}"#),
            Some((20, 500))
        );
        assert_eq!(parse_resize(r#"{"type":"other","cols":80,"rows":24}"#), None);
        assert_eq!(parse_resize(r#"{"type":"resize","cols":-1,"rows":24}"#), None);
        assert_eq!(parse_resize("not json"), None);
    }

    #[test]
    fn an_attach_names_its_size_and_what_it_drew() {
        let sized = |text: &str| parse_attach(text).map(|ask| (ask.cols, ask.rows, ask.have));
        assert_eq!(
            sized(r#"{"type":"attach","cols":100,"rows":30,"have":4096}"#),
            Some((100, 30, Some(4096)))
        );
        assert_eq!(
            sized(r#"{"type":"attach","cols":100,"rows":30,"have":null}"#),
            Some((100, 30, None))
        );
        assert_eq!(sized(r#"{"type":"resize","cols":80,"rows":24}"#), Some((80, 24, None)));
        // a thread terminal's attach: 1000 columns at most, a restart and the history wanted (§4.7)
        let thread =
            parse_attach(r#"{"type":"attach","cols":2000,"rows":900,"restart":true,"maxHistory":4096}"#).unwrap();
        assert_eq!(
            (thread.cols, thread.rows, thread.restart, thread.max_history),
            (1000, 500, true, Some(4096))
        );
        assert_eq!(parse_attach(r#"{"type":"ack","count":1}"#), None);
        assert_eq!(parse_ack(r#"{"type":"ack","count":100000}"#), Some(100_000));
        assert_eq!(parse_ack(r#"{"type":"attach","count":1}"#), None);
        assert_eq!(parse_view(r#"{"type":"view","visible":false}"#), Some(false));
    }

    #[test]
    fn a_session_id_is_taken_from_the_query_only_when_it_is_plain() {
        assert_eq!(session_of("session=abc-DEF_123").as_deref(), Some("abc-DEF_123"));
        assert_eq!(session_of("x=1&session=abc").as_deref(), Some("abc"));
        assert_eq!(session_of("session=a%20b"), None);
        assert_eq!(session_of("session="), None);
        assert_eq!(session_of("other=1"), None);
    }
}
