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

//! The serve mode's routes (plans/archive/Candle-Vulkan.md §6, RH2), on the runtime's thread: who may ask (before anything
//! else), the path and method, the body's type, and the body read within its limit and its time. The request is read
//! by moqui-ml-api and run on the call's own thread ([`super::calls`]), whose first piece is the answer's start.
//!
//! - **Who may ask**: with keys, a request's `Authorization: Bearer <key>` must be one (else one uniform 401, whatever
//!   the path). With none (the command line allows that only on loopback), its `Host` must be `localhost` or a
//!   loopback address and an `Origin`, when it has one, the same: so a web page the user opens cannot reach the
//!   engine, neither by a blind cross-site request nor by a name rebound to 127.0.0.1. A refusal closes the
//!   connection, and only a request that passed admits its connection ([`super::server::Slots`]).
//! - **The body's type**: every route but the transcription's takes `application/json` alone, so no cross-site
//!   "simple" request (a form, `text/plain`) reaches one without a preflight.
//!
//! | Route | Mode |
//! | --- | --- |
//! | `GET /v1/models`, `GET /v1/models/{id}` | every model offered |
//! | `POST /v1/chat/completions`, `POST /v1/responses` | chat |
//! | `POST /v1/embeddings` | embed |
//! | `POST /v1/audio/transcriptions` (multipart) | stt |
//! | `POST /v1/audio/speech` | tts |
//! | `POST /v1/images/generations` | image |
//! | `POST /v1/images/edits` (multipart) | image |
//! | `POST /v1/rerank` | classify |

use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;

use bytes::Bytes;
use hyper::body::{Body as _, Incoming};
use hyper::header::{HeaderMap, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use moqui_ml_api::request::Kind;
use moqui_ml_api::ApiError;
use serde_json::Value as Json;
use tokio::sync::mpsc;

use super::admin::Principal;
use super::calls::{self, Reply};
use super::server::{Body, Cut, Out, Watch};
use super::{State, FORM_OVERHEAD};

/// The pieces of an answer that wait for its connection: a few of a stream's frames.
const OUT_QUEUE: usize = 64;

/// A route of the API.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Route {
    Models,
    Model(String),
    /// A call: the API's kind, or rerank when `None`.
    Call(Option<Kind>),
}

/// A JSON answer.
pub(super) fn json(status: u16, body: &Json) -> Response<Body> {
    answer(status, "application/json", Bytes::from(body.to_string()))
}

/// An answer of `status`, its `body` of `content_type`.
pub(super) fn answer(status: u16, content_type: &'static str, body: Bytes) -> Response<Body> {
    let mut response = Response::new(Body::Full(Some(body)));
    *response.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    response
        .headers_mut()
        .insert(hyper::header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

/// A refusal in OpenAI's shape.
pub(super) fn refusal(error: &ApiError) -> Response<Body> {
    json(error.status, &error.json())
}

/// A refusal that closes the connection after it.
fn closing(mut response: Response<Body>) -> Response<Body> {
    response
        .headers_mut()
        .insert(hyper::header::CONNECTION, HeaderValue::from_static("close"));
    response
}

/// Whether `host` (a `Host` header's, or an `Origin`'s authority: a name or an address, with or without a port) is
/// this machine's loopback: `localhost`, or a loopback address.
fn loopback_host(host: &str) -> bool {
    let port_ok = |port: &str| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit());
    let name = match host.strip_prefix('[') {
        // [::1], [::1]:port
        Some(rest) => match rest.split_once(']') {
            Some((address, "")) => address,
            Some((address, after)) if after.strip_prefix(':').is_some_and(port_ok) => address,
            _ => return false,
        },
        None => match host.rsplit_once(':') {
            Some((name, port)) if port_ok(port) => name,
            Some(_) => return false,
            None => host,
        },
    };
    let name = name.strip_suffix('.').unwrap_or(name);
    name.eq_ignore_ascii_case("localhost")
        || name
            .parse::<IpAddr>()
            .is_ok_and(|address| address.to_canonical().is_loopback())
}

/// With no keys: the request comes from this machine's own name for itself, and from no web page of another origin.
fn local_only(headers: &HeaderMap) -> Result<(), ApiError> {
    let forbidden = |code: &str, message: &str| ApiError::new(403, "invalid_request_error", Some(code), None, message);
    let once = |name: hyper::header::HeaderName| headers.get_all(name).iter().count() <= 1;
    if !once(hyper::header::HOST) || !once(hyper::header::ORIGIN) {
        return Err(forbidden(
            "duplicate_header",
            "a request to a helper with no keys has one Host and at most one Origin",
        ));
    }
    let host = headers.get(hyper::header::HOST).and_then(|value| value.to_str().ok());
    if !host.is_some_and(loopback_host) {
        return Err(forbidden(
            "host_not_allowed",
            "a helper with no keys answers only a Host of localhost or a loopback address",
        ));
    }
    if let Some(origin) = headers.get(hyper::header::ORIGIN) {
        let authority = origin
            .to_str()
            .ok()
            .and_then(|origin| origin.split_once("://"))
            .map(|(_, rest)| rest.split('/').next().unwrap_or_default());
        if !authority.is_some_and(loopback_host) {
            return Err(forbidden(
                "origin_not_allowed",
                "a helper with no keys answers no web page of another origin",
            ));
        }
    }
    Ok(())
}

/// The caller of a request: its key's number (`key-1`, in the keys file's order), or `local` when the helper serves
/// without keys (and the request passed [`local_only`]). The engine shares its sessions fairly by it, and a chat's
/// cache is kept in its namespace.
fn caller(state: &State, headers: &HeaderMap, managing: bool) -> Result<Principal, Box<Response<Body>>> {
    if state.keys.is_none() && state.admin.is_none() {
        return match local_only(headers) {
            Ok(()) => Ok(Principal::Inference(0)),
            Err(error) => Err(Box::new(closing(refusal(&error)))),
        };
    };
    let mut auth = headers.get_all(hyper::header::AUTHORIZATION).iter();
    let presented = auth
        .next()
        .filter(|_| auth.next().is_none())
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            let (scheme, key) = value.trim().split_once(' ')?;
            scheme.eq_ignore_ascii_case("bearer").then(|| key.trim())
        });
    match presented.and_then(|key| match &state.admin {
        Some(admin) => admin.authenticate(key, managing),
        None => state.keys.as_ref()?.find(key).map(Principal::Inference),
    }) {
        Some(principal) => Ok(principal),
        None => {
            let mut response = refusal(&ApiError::new(
                401,
                "invalid_request_error",
                Some("invalid_api_key"),
                None,
                "an API key is required: Authorization: Bearer <key>",
            ));
            response
                .headers_mut()
                .insert(hyper::header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
            Err(Box::new(closing(response)))
        }
    }
}

/// The route of `method` on `path`, or the refusal (boxed: an answer is large beside a route).
fn route(method: &Method, path: &str) -> Result<Route, Box<Response<Body>>> {
    let path = path.trim_end_matches('/');
    let (route, allowed) = match path {
        "/v1/models" => (Route::Models, Method::GET),
        "/v1/chat/completions" => (Route::Call(Some(Kind::Chat)), Method::POST),
        "/v1/responses" => (Route::Call(Some(Kind::Responses)), Method::POST),
        "/v1/embeddings" => (Route::Call(Some(Kind::Embeddings)), Method::POST),
        "/v1/audio/transcriptions" => (Route::Call(Some(Kind::Transcriptions)), Method::POST),
        "/v1/audio/speech" => (Route::Call(Some(Kind::Speech)), Method::POST),
        "/v1/images/generations" => (Route::Call(Some(Kind::Images)), Method::POST),
        "/v1/images/edits" => (Route::Call(Some(Kind::ImageEdits)), Method::POST),
        "/v1/rerank" => (Route::Call(None), Method::POST),
        _ => match path.strip_prefix("/v1/models/").filter(|id| !id.is_empty()) {
            Some(id) => (Route::Model(id.to_string()), Method::GET),
            None => {
                let shown: String = path.chars().take(100).collect();
                return Err(Box::new(refusal(&ApiError::new(
                    404,
                    "invalid_request_error",
                    Some("unknown_url"),
                    None,
                    &format!(
                        "the helper has no {shown:?}; it serves /v1/models, /v1/chat/completions, /v1/responses, \
                         /v1/embeddings, /v1/audio/transcriptions, /v1/audio/speech, /v1/images/generations, \
                         /v1/images/edits and /v1/rerank"
                    ),
                ))));
            }
        },
    };
    if method != allowed {
        let allowed = if allowed == Method::GET { "GET" } else { "POST" };
        let mut response = refusal(&ApiError::new(
            405,
            "invalid_request_error",
            Some("method_not_allowed"),
            None,
            &format!("use {allowed}"),
        ));
        response
            .headers_mut()
            .insert(hyper::header::ALLOW, HeaderValue::from_static(allowed));
        return Err(Box::new(response));
    }
    Ok(route)
}

/// The models offered, each with a chat model's context once its script said it.
fn model_entry(model: &super::Offered) -> Json {
    let context = super::lock(&model.info).as_ref().and_then(|info| info.context);
    moqui_ml_api::models::entry(&model.spec.id, "moqui", context)
}

/// Serves one request.
pub(super) async fn handle(state: Arc<State>, request: Request<Incoming>, watch: Arc<Watch>) -> Response<Body> {
    let managing = state.admin.is_some() && request.uri().path().starts_with("/moqui/");
    let caller = match caller(&state, request.headers(), managing) {
        Ok(caller) => caller,
        Err(response) => return *response,
    };
    watch.slot.admit();
    let caller = match caller {
        Principal::Bootstrap => return super::admin::handle(state, request, true).await,
        Principal::Manager => return super::admin::handle(state, request, false).await,
        Principal::Inference(0) => "local".to_owned(),
        Principal::Inference(number) => format!("key-{number}"),
    };
    let route = match route(request.method(), request.uri().path()) {
        Ok(route) => route,
        Err(response) => return *response,
    };
    match route {
        Route::Models => {
            let data = super::lock(&state.models)
                .iter()
                .map(|model| model_entry(model))
                .collect();
            json(200, &moqui_ml_api::models::list(data))
        }
        Route::Model(id) => match state.model(&id) {
            Some(model) => json(200, &model_entry(&model)),
            None => refusal(&calls::not_found(&id)),
        },
        Route::Call(kind) => call(state, kind, request, caller).await,
    }
}

/// The body of `request`, at most `limit` bytes, within the body's time.
pub(super) async fn read_body(state: &State, request: Request<Incoming>, limit: usize) -> Result<Bytes, ApiError> {
    let too_large = || {
        ApiError::new(
            413,
            "invalid_request_error",
            Some("request_too_large"),
            None,
            &format!("the request body is over {limit} bytes"),
        )
    };
    let declared = request
        .headers()
        .get(hyper::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if declared.is_some_and(|length| length > limit as u64) {
        return Err(too_large());
    }
    let mut body = request.into_body();
    let read = async {
        let mut out: Vec<u8> = Vec::new();
        while let Some(frame) = std::future::poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
            let frame = frame.map_err(|error| {
                ApiError::invalid(None, "invalid_body", &format!("the request body did not read: {error}"))
            })?;
            if let Ok(data) = frame.into_data() {
                if out.len() + data.len() > limit {
                    return Err(too_large());
                }
                out.extend_from_slice(&data);
            }
        }
        Ok(Bytes::from(out))
    };
    tokio::time::timeout(state.limits.body_timeout, read)
        .await
        .unwrap_or_else(|_| {
            Err(ApiError::new(
                408,
                "invalid_request_error",
                Some("request_timeout"),
                None,
                "the request body did not come in time",
            ))
        })
}

/// Whether `content_type` is JSON's (`application/json`, with parameters or not).
pub(super) fn is_json(content_type: Option<&str>) -> bool {
    content_type.is_some_and(|content_type| {
        content_type
            .split(';')
            .next()
            .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
    })
}

/// A call (`kind`, or rerank when `None`): its body read here, then read, checked and run on a thread of its own; the
/// answer is its first piece, whole or the start of a stream.
async fn call(state: Arc<State>, kind: Option<Kind>, request: Request<Incoming>, caller: String) -> Response<Body> {
    let content_type = request
        .headers()
        .get(hyper::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let limit = match kind {
        Some(Kind::Transcriptions) => usize::try_from(state.limits.audio_bytes)
            .unwrap_or(usize::MAX)
            .saturating_add(FORM_OVERHEAD),
        Some(Kind::ImageEdits) => moqui_ml_api::making::MAX_IMAGES_BYTES + FORM_OVERHEAD,
        _ if !is_json(content_type.as_deref()) => {
            return refusal(&ApiError::new(
                415,
                "invalid_request_error",
                Some("unsupported_media_type"),
                None,
                "the body is application/json",
            ));
        }
        Some(Kind::Chat | Kind::Responses) if super::lock(&state.models).iter().any(|model| model.sees) => {
            state.limits.image_body.max(state.limits.json_body)
        }
        _ => state.limits.json_body,
    };
    let body = match read_body(&state, request, limit).await {
        Ok(body) => body,
        Err(error) => return refusal(&error),
    };
    let (sender, mut pieces) = mpsc::channel(OUT_QUEUE);
    let cut = Arc::new(Cut::default());
    let reply = Reply::new(
        sender,
        tokio::runtime::Handle::current(),
        Arc::clone(&cut),
        state.limits.answer_grace,
    );
    let thread_state = Arc::clone(&state);
    let started_thread = std::thread::Builder::new()
        .name("ml-api-call".to_string())
        .spawn(move || calls::serve(&thread_state, kind, content_type.as_deref(), &body, &caller, &reply));
    if let Err(error) = started_thread {
        tracing::error!("a call's thread did not start: {error}");
        return refusal(&ApiError::new(
            503,
            "server_error",
            None,
            None,
            "the helper could not start the call",
        ));
    }
    match pieces.recv().await {
        Some(Out::Whole {
            status,
            content_type,
            body,
        }) => {
            // Whole is terminal. The call thread still owns the model and session until it drops
            // the only sender. Finish that handoff before a client can immediately unload the model.
            while pieces.recv().await.is_some() {}
            answer(status, content_type, body)
        }
        Some(Out::Start(content_type)) => {
            let mut response = Response::new(Body::Stream {
                pieces,
                cut,
                stall: state.limits.write_stall,
                wake: None,
                ended: false,
            });
            response
                .headers_mut()
                .insert(hyper::header::CONTENT_TYPE, HeaderValue::from_static(content_type));
            response
                .headers_mut()
                .insert(hyper::header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
            response
        }
        Some(Out::Data(_) | Out::End | Out::Abort) | None => refusal(&ApiError::new(
            500,
            "server_error",
            None,
            None,
            "the call ended with no answer",
        )),
    }
}

#[cfg(test)]
#[path = "routes_tests.rs"]
mod tests;
