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

//! Same-origin browser endpoints. A ticket only supplements a live session.
//! RPC tickets are node-local. Reconnect without one or issue a fresh one after a node change.

use super::{
    plain, run_socket, session_cookie, session_user, verify_session_cookie, Closing, CoreError, Credential, HttpState,
    RequestSite, Session, SocketSlot, MAX_FRAME,
};
use axum::{
    extract::{ws::WebSocketUpgrade, RawQuery, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use moqui_lib::sync::lock;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub(crate) fn routes(router: Router<Arc<HttpState>>) -> Router<Arc<HttpState>> {
    let router = if let Some(root) = web_root() {
        router
            .route("/agent-code", get(web))
            .route("/agent-code/", get(web))
            .route("/agent-code/{*rest}", get(web))
            .layer(axum::Extension(root))
    } else {
        router
    };
    router
        .route("/.well-known/t3/environment", get(discover))
        .route("/api/auth/session", get(auth))
        .route("/api/auth/websocket-ticket", post(ticket))
        .route("/api/auth/websocket-ticket/rpc", post(ticket))
        .route("/api/orchestration/shell", get(shell))
        .route("/api/projects", get(shell))
        .route("/api/orchestration/threads/{thread_id}", get(detail))
        .route("/api/orchestration/threads/{thread_id}/bounded", get(detail))
        .route("/api/orchestration/threads/{thread_id}/transcript", get(detail))
        .route("/ws", get(upgrade).connect(upgrade))
}

fn reply(value: Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

async fn discover(State(state): State<Arc<HttpState>>) -> Response {
    let result = crate::worker::on_pool(&Arc::downgrade(&state.factory), |factory| {
        let facade = factory
            .entity()
            .ok_or_else(|| CoreError::new("missing entity facade"))?;
        let _authz =
            moqui_core::context::ExecutionContext::with_current(moqui_core::context::ExecutionContext::disable_authz);
        moqui_code::t3::descriptor(&facade, factory.runtime_dir(), false).map_err(|e| CoreError::new(e.to_string()))
    })
    .await;
    result.map_or_else(|_| plain(503, "environment unavailable"), reply)
}

struct Browser {
    session: String,
    user: String,
}

async fn browser(
    state: &HttpState,
    headers: &HeaderMap,
    site: &RequestSite,
    require_origin: bool,
) -> Result<Browser, (u16, &'static str)> {
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let matched = match origins.next() {
        Some(origin) => origin.to_str().ok().is_some_and(|value| site.same_origin(value)) && origins.next().is_none(),
        None => !require_origin,
    };
    if !matched
        || headers
            .get("sec-fetch-site")
            .is_some_and(|v| v != "same-origin" && v != "none")
    {
        return Err((403, "origin not allowed"));
    }
    let session = session_cookie(headers, site.https())
        .and_then(|cookie| verify_session_cookie(&cookie).ok().flatten())
        .filter(|s| !s.is_empty())
        .ok_or((401_u16, "unauthorized"))?;
    let factory = Arc::clone(&state.factory);
    let id = session.clone();
    let client = site.client_text();
    let user = tokio::task::spawn_blocking(move || session_user(factory, id, client))
        .await
        .ok()
        .and_then(Result::ok)
        .ok_or((503_u16, "session unavailable"))?
        .ok_or((401_u16, "unauthorized"))?;
    let actor = user.clone();
    let allowed = crate::worker::on_pool(&Arc::downgrade(&state.factory), move |_| {
        moqui_core::user::as_user(&actor, || moqui_core::user::has_permission(moqui_code::USE_PERMISSION))
            .unwrap_or(Ok(false))
    })
    .await;
    match allowed {
        Ok(true) => Ok(Browser { session, user }),
        Ok(false) => Err((403, "permission denied")),
        Err(_) => Err((503, "permission unavailable")),
    }
}

async fn auth(State(state): State<Arc<HttpState>>, headers: HeaderMap, site: RequestSite) -> Response {
    match browser(&state, &headers, &site, false).await {
        Ok(_) => reply(moqui_code::t3::session_state(site.https(), true)),
        Err((401, _)) => reply(moqui_code::t3::session_state(site.https(), false)),
        Err((status, message)) => plain(status, message),
    }
}

async fn shell(
    State(state): State<Arc<HttpState>>,
    headers: HeaderMap,
    site: RequestSite,
    uri: axum::http::Uri,
) -> Response {
    if headers.get("x-t3-orchestration-protocol").is_some_and(|v| v != "2") {
        return plain(426, "unsupported protocol");
    }
    let who = match browser(&state, &headers, &site, false).await {
        Ok(who) => who,
        Err((status, message)) => return plain(status, message),
    };
    let snapshot = crate::worker::on_pool(&Arc::downgrade(&state.factory), move |factory| {
        let facade = factory
            .entity()
            .ok_or_else(|| CoreError::new("missing entity facade"))?;
        moqui_core::user::as_user(&who.user, || moqui_code::t3::snapshot(&facade, &who.user))
            .ok_or_else(|| CoreError::new("unknown user"))?
            .map_err(|e| CoreError::new(e.to_string()))
    })
    .await;
    snapshot.map_or_else(
        |_| plain(503, "snapshot unavailable"),
        |value| {
            if uri.path() == "/api/projects" {
                let updated = value["projects"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p["updatedAt"].as_str())
                    .max()
                    .unwrap_or("1970-01-01T00:00:00.000Z");
                reply(json!({"projects":value["projects"],"updatedAt":updated}))
            } else {
                reply(value)
            }
        },
    )
}

async fn detail(
    State(state): State<Arc<HttpState>>,
    headers: HeaderMap,
    site: RequestSite,
    axum::extract::Path(id): axum::extract::Path<String>,
    uri: axum::http::Uri,
) -> Response {
    if headers.get("x-t3-orchestration-protocol").is_some_and(|v| v != "2") {
        return plain(426, "unsupported protocol");
    }
    let who = match browser(&state, &headers, &site, false).await {
        Ok(who) => who,
        Err((status, message)) => return plain(status, message),
    };
    let transcript = uri
        .path()
        .strip_prefix("/api/orchestration/threads/")
        .is_some_and(|path| path.ends_with("/transcript"));
    let result = crate::worker::on_pool(&Arc::downgrade(&state.factory), move |factory| {
        let facade = factory
            .entity()
            .ok_or_else(|| CoreError::new("missing entity facade"))?;
        let env = moqui_code::ws::Env {
            facade: &facade,
            runtime: factory.runtime_dir(),
        };
        moqui_core::user::as_user(&who.user, || moqui_code::t3::detail(&env, &who.user, &id, transcript))
            .ok_or_else(|| CoreError::new("unknown user"))?
            .map_err(|e| CoreError::new(e.to_string()))
    })
    .await;
    result.map_or_else(|_| plain(404, "thread unavailable"), reply)
}

pub(super) const TTL: Duration = Duration::from_secs(30);
#[derive(Default)]
pub(super) struct Tickets(HashMap<String, (String, Instant)>);
impl Tickets {
    pub(super) fn issue(&mut self, session: String, now: Instant) -> Result<String, u16> {
        self.0.retain(|_, (_, expires)| *expires > now);
        if self.0.len() >= 4096 || self.0.values().filter(|(owner, _)| *owner == session).count() >= 16 {
            return Err(429);
        }
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes).map_err(|_| 503_u16)?;
        let ticket = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        self.0.insert(ticket.clone(), (session, now + TTL));
        Ok(ticket)
    }

    pub(super) fn consume(&mut self, ticket: &str, session: &str, now: Instant) -> bool {
        self.0
            .remove(ticket)
            .is_some_and(|(owner, expires)| owner == session && now < expires)
    }
}

fn tickets() -> &'static Mutex<Tickets> {
    static TICKETS: OnceLock<Mutex<Tickets>> = OnceLock::new();
    TICKETS.get_or_init(Mutex::default)
}

async fn ticket(State(state): State<Arc<HttpState>>, headers: HeaderMap, site: RequestSite) -> Response {
    let who = match browser(&state, &headers, &site, true).await {
        Ok(who) => who,
        Err((status, message)) => return plain(status, message),
    };
    match lock(tickets()).issue(who.session, Instant::now()) {
        Ok(token) => reply(json!({"ticket":token,"expiresAt":(jiff::Timestamp::now()+TTL).to_string()})),
        Err(status) => plain(status, "ticket unavailable"),
    }
}

pub(super) fn rpc_ticket(query: &str) -> Result<Option<String>, u16> {
    let mut ticket = None;
    for (name, value) in form_urlencoded::parse(query.as_bytes()) {
        match name.as_ref() {
            "orchestrationProtocol" if value != "2" => return Err(426),
            "wsTicket" if ticket.is_some() || value.is_empty() => return Err(401),
            "wsTicket" => ticket = Some(value.into_owned()),
            _ => {}
        }
    }
    Ok(ticket)
}

async fn upgrade(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    site: RequestSite,
    RawQuery(query): RawQuery,
    Closing(shutdown): Closing,
    State(state): State<Arc<HttpState>>,
) -> Response {
    let who = match browser(&state, &headers, &site, true).await {
        Ok(who) => who,
        Err((status, message)) => return plain(status, message),
    };
    match rpc_ticket(query.as_deref().unwrap_or_default()) {
        Err(status) => return plain(status, "invalid RPC handshake"),
        Ok(Some(ref token)) if !lock(tickets()).consume(token, &who.session, Instant::now()) => {
            return plain(401, "invalid RPC ticket")
        }
        _ => {}
    }
    let Some(slot) = SocketSlot::take(&who.user) else {
        return plain(429, "too many Agent Code sockets");
    };
    let factory = Arc::clone(&state.factory);
    let split = form_urlencoded::parse(query.as_deref().unwrap_or_default().as_bytes())
        .any(|(key, value)| key == "frameParts" && value == "1");
    let session = Session::browser(who.user, site.https());
    let client = site.client_text();
    ws.max_message_size(MAX_FRAME).on_upgrade(move |socket| {
        run_socket(
            socket,
            factory,
            session,
            (Credential::Session(who.session), client),
            slot,
            split,
            shutdown,
        )
    })
}

#[derive(Clone)]
struct WebRoot(std::path::PathBuf);

fn web_root() -> Option<WebRoot> {
    let root = std::path::PathBuf::from(std::env::var_os("MOQUI_AGENT_WEB_DIST")?);
    if !root.is_absolute() || root.parent().is_none() || root.is_symlink() || asset(&root, "").is_none() {
        tracing::error!("Agent Code web bundle disabled: use an absolute directory with index.html");
        return None;
    }
    Some(WebRoot(root))
}

async fn web(
    State(state): State<Arc<HttpState>>,
    axum::Extension(root): axum::Extension<WebRoot>,
    headers: HeaderMap,
    site: RequestSite,
    uri: axum::http::Uri,
) -> Response {
    if let Err((status, message)) = browser(&state, &headers, &site, false).await {
        return plain(status, message);
    }
    if uri.path() == "/agent-code" {
        return axum::response::Redirect::permanent("/agent-code/").into_response();
    }
    let Some(path) = uri.path().strip_prefix("/agent-code/") else {
        return plain(404, "not found");
    };
    let path = path.to_string();
    match tokio::task::spawn_blocking(move || asset(&root.0, &path)).await {
        Ok(Some((mime, cache, bytes))) => (
            [
                (header::CONTENT_TYPE, mime),
                (header::CACHE_CONTROL, cache),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::X_FRAME_OPTIONS, "SAMEORIGIN"),
                (header::REFERRER_POLICY, "same-origin"),
            ],
            bytes,
        )
            .into_response(),
        _ => plain(404, "not found"),
    }
}

type Asset = (&'static str, &'static str, Vec<u8>);

// Operator-owned, read-only build output. Never serve source maps, hidden files,
// symbolic links or arbitrary HTML. Route only document navigation to index.html.
pub(super) fn asset(root: &std::path::Path, path: &str) -> Option<Asset> {
    use std::io::Read;
    const MAX_BYTES: u64 = 64 * 1024 * 1024;
    let path = path.strip_suffix('/').unwrap_or(path);
    if path.len() > 2048
        || path.starts_with('/')
        || (!path.is_empty()
            && path.split('/').any(|p| {
                p.is_empty()
                    || p.starts_with('.')
                    || !p
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'@'))
            }))
    {
        return None;
    }
    let name = path.rsplit('/').next()?;
    let (file, mime) = match name.rsplit_once('.').map(|(_, ext)| ext) {
        None if path == "LICENSE" || path.starts_with("assets/LICENSE_LIBERATION-") => {
            (path, "text/plain; charset=utf-8")
        }
        None if path != "assets" && !path.starts_with("assets/") => ("index.html", "text/html; charset=utf-8"),
        Some("html") if matches!(path, "index.html" | "epub-preview.html") => (path, "text/html; charset=utf-8"),
        Some("js" | "mjs") => (path, "text/javascript; charset=utf-8"),
        Some("css") => (path, "text/css; charset=utf-8"),
        Some("wasm") => (path, "application/wasm"),
        Some("woff") => (path, "font/woff"),
        Some("woff2") => (path, "font/woff2"),
        Some("ttf") => (path, "font/ttf"),
        Some("png") => (path, "image/png"),
        Some("svg") => (path, "image/svg+xml"),
        Some("ico") => (path, "image/x-icon"),
        Some("webp") => (path, "image/webp"),
        Some("jpg" | "jpeg") => (path, "image/jpeg"),
        Some("webmanifest") => (path, "application/manifest+json"),
        Some("json") if path.starts_with("assets/") || path == "third-party-licenses.json" => {
            (path, "application/json")
        }
        Some("glb") => (path, "model/gltf-binary"),
        Some("icc" | "bin" | "data" | "zst" | "bcmap" | "pfb") => (path, "application/octet-stream"),
        Some("mp3") => (path, "audio/mpeg"),
        Some("ogg") => (path, "audio/ogg"),
        Some("wav") => (path, "audio/wav"),
        _ => return None,
    };
    let mut source = root.to_owned();
    for part in file.split('/') {
        source.push(part);
        if source.is_symlink() {
            return None;
        }
    }
    let metadata = source.metadata().ok()?;
    if !metadata.is_file()
        || metadata.len() > MAX_BYTES
        || !source.canonicalize().ok()?.starts_with(root.canonicalize().ok()?)
    {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(source)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let hashed = path.starts_with("assets/")
        && name.rsplit_once('.').is_some_and(|(stem, _)| {
            stem.len() > 9
                && stem.as_bytes()[stem.len() - 9] == b'-'
                && stem.as_bytes()[stem.len() - 8..]
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        });
    let cache = if hashed {
        "private, max-age=31536000, immutable"
    } else {
        "private, no-store"
    };
    Some((mime, cache, bytes))
}
