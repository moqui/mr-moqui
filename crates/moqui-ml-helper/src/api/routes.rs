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

//! The serve mode's routes (plans/Candle-Vulkan.md §6, RH2): the path and method, the key (before the body is read),
//! the body read within its limit and its time, the request read by moqui-ml-api, the model looked up (the engine's
//! model ids; another is 404 `model_not_found`, one of another mode 400 `unsupported_model`), and the call handed to
//! its thread ([`super::calls`]), whose first piece is the answer's start.
//!
//! | Route | Mode |
//! | --- | --- |
//! | `GET /v1/models`, `GET /v1/models/{id}` | every model offered |
//! | `POST /v1/chat/completions`, `POST /v1/responses` | chat |
//! | `POST /v1/embeddings` | embed |
//! | `POST /v1/audio/transcriptions` (multipart) | stt |
//! | `POST /v1/audio/speech` | tts |
//! | `POST /v1/rerank` | classify |

use std::pin::Pin;
use std::sync::Arc;

use bytes::Bytes;
use hyper::body::{Body as _, Incoming};
use hyper::header::{HeaderMap, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use moqui_ml::catalog::Mode;
use moqui_ml_api::request::{self, Kind};
use moqui_ml_api::{audio, rerank, ApiError};
use serde_json::Value as Json;
use tokio::sync::mpsc;

use super::calls::{self, Call, Reply};
use super::server::{Body, Busy, Out, Watch};
use super::{State, FORM_OVERHEAD};

/// The pieces of an answer that wait for its connection: a few of a stream's frames.
const OUT_QUEUE: usize = 64;

/// A route of the API.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Route {
    Models,
    Model(String),
    Call(Kind),
    Rerank,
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

/// The route of `method` on `path`, or the refusal (boxed: an answer is large beside a route).
fn route(method: &Method, path: &str) -> Result<Route, Box<Response<Body>>> {
    let path = path.trim_end_matches('/');
    let (route, allowed) = match path {
        "/v1/models" => (Route::Models, Method::GET),
        "/v1/chat/completions" => (Route::Call(Kind::Chat), Method::POST),
        "/v1/responses" => (Route::Call(Kind::Responses), Method::POST),
        "/v1/embeddings" => (Route::Call(Kind::Embeddings), Method::POST),
        "/v1/audio/transcriptions" => (Route::Call(Kind::Transcriptions), Method::POST),
        "/v1/audio/speech" => (Route::Call(Kind::Speech), Method::POST),
        "/v1/rerank" => (Route::Rerank, Method::POST),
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
                         /v1/embeddings, /v1/audio/transcriptions, /v1/audio/speech and /v1/rerank"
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

/// The caller of a request: its key's number (`key-1`, in the keys file's order), or `local` when the helper serves
/// without keys. The engine shares its sessions fairly by it, and a chat's cache is kept in its namespace.
fn caller(state: &State, headers: &HeaderMap) -> Result<String, Box<Response<Body>>> {
    let Some(keys) = &state.keys else {
        return Ok("local".to_string());
    };
    let presented = headers
        .get(hyper::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            let (scheme, key) = value.trim().split_once(' ')?;
            scheme.eq_ignore_ascii_case("bearer").then(|| key.trim())
        });
    match presented.and_then(|key| keys.find(key)) {
        Some(number) => Ok(format!("key-{number}")),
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
            Err(Box::new(response))
        }
    }
}

/// The models offered, each with a chat model's context once its script said it.
fn model_entry(state: &State, at: usize) -> Json {
    let model = &state.models[at];
    let context = super::lock(&model.info).as_ref().and_then(|info| info.context);
    moqui_ml_api::models::entry(&model.spec.id, "moqui", context)
}

fn not_found(model: &str) -> ApiError {
    let shown: String = model.chars().take(200).collect();
    ApiError::new(
        404,
        "invalid_request_error",
        Some("model_not_found"),
        Some("model"),
        &format!("The model `{shown}` does not exist or you do not have access to it."),
    )
}

/// Serves one request.
pub(super) async fn handle(state: Arc<State>, request: Request<Incoming>, watch: Arc<Watch>) -> Response<Body> {
    let busy = Busy::new(&watch);
    let route = match route(request.method(), request.uri().path()) {
        Ok(route) => route,
        Err(response) => return *response,
    };
    let caller = match caller(&state, request.headers()) {
        Ok(caller) => caller,
        Err(response) => return *response,
    };
    match route {
        Route::Models => {
            let data = (0..state.models.len()).map(|at| model_entry(&state, at)).collect();
            json(200, &moqui_ml_api::models::list(data))
        }
        Route::Model(id) => match state.model(&id) {
            Some(at) => json(200, &model_entry(&state, at)),
            None => refusal(&not_found(&id)),
        },
        Route::Call(kind) => call(state, Some(kind), request, caller, busy).await,
        Route::Rerank => call(state, None, request, caller, busy).await,
    }
}

/// The body of `request`, at most `limit` bytes, within the body's time.
async fn read_body(state: &State, request: Request<Incoming>, limit: usize) -> Result<Bytes, ApiError> {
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

/// A call's request read: the model it names and what the call needs.
fn read_call(state: &State, kind: Option<Kind>, content_type: Option<&str>, body: &[u8]) -> Result<Call, ApiError> {
    Ok(match kind {
        None => {
            let fields = request::parse_body(body)?;
            Call::Rerank(rerank::read(&Json::Object(fields))?)
        }
        Some(Kind::Transcriptions) => {
            let content_type = audio::check_form_type(content_type)?;
            let form = super::form::read(content_type, body)?;
            let files: Vec<audio::FilePart<'_>> = form
                .files
                .iter()
                .map(|file| audio::FilePart {
                    field_name: &file.field_name,
                    size: file.bytes.len() as u64,
                })
                .collect();
            let file = &form.files[audio::check_parts(&form.fields, &files, state.limits.audio_bytes)?];
            let bytes = body[file.bytes.clone()].to_vec();
            Call::Api(audio::read_transcription(&form.fields, bytes, &file.content_type)?)
        }
        Some(kind) => Call::Api(request::prepare(kind, body)?),
    })
}

/// The mode a call's model must be of.
fn mode_of(kind: Option<Kind>) -> Mode {
    match kind {
        None => Mode::Classify,
        Some(Kind::Chat | Kind::Responses) => Mode::Chat,
        Some(Kind::Embeddings) => Mode::Embed,
        Some(Kind::Transcriptions) => Mode::Stt,
        Some(Kind::Speech) => Mode::Tts,
    }
}

/// A call (`kind`, or rerank when `None`): read, its model found, and run on a thread of its own; the answer is its
/// first piece, whole or the start of a stream.
async fn call(
    state: Arc<State>,
    kind: Option<Kind>,
    request: Request<Incoming>,
    caller: String,
    busy: Busy,
) -> Response<Body> {
    let limit = match kind {
        Some(Kind::Transcriptions) => usize::try_from(state.limits.audio_bytes)
            .unwrap_or(usize::MAX)
            .saturating_add(FORM_OVERHEAD),
        _ => state.limits.json_body,
    };
    let content_type = request
        .headers()
        .get(hyper::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let body = match read_body(&state, request, limit).await {
        Ok(body) => body,
        Err(error) => return refusal(&error),
    };
    let call = match read_call(&state, kind, content_type.as_deref(), &body) {
        Ok(call) => call,
        Err(error) => return refusal(&error),
    };
    drop(body);
    let Some(at) = state.model(call.model()) else {
        return refusal(&not_found(call.model()));
    };
    let mode = mode_of(kind);
    if state.models[at].spec.mode != mode {
        return refusal(&ApiError::invalid(
            Some("model"),
            "unsupported_model",
            &format!(
                "model {} is a {} model, and this route takes a {} model",
                state.models[at].spec.id,
                state.models[at].spec.mode.name(),
                mode.name()
            ),
        ));
    }
    let (sender, mut pieces) = mpsc::channel(OUT_QUEUE);
    let reply = Reply::new(sender);
    let thread_state = Arc::clone(&state);
    let started = std::thread::Builder::new()
        .name(format!("ml-api-{}", mode.name()))
        .spawn(move || calls::run(&thread_state, at, call, &caller, &reply));
    if let Err(error) = started {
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
        }) => answer(status, content_type, body),
        Some(Out::Start(content_type)) => {
            let mut response = Response::new(Body::Stream { pieces, _busy: busy });
            response
                .headers_mut()
                .insert(hyper::header::CONTENT_TYPE, HeaderValue::from_static(content_type));
            response
                .headers_mut()
                .insert(hyper::header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
            response
        }
        Some(Out::Data(_) | Out::Abort) | None => refusal(&ApiError::new(
            500,
            "server_error",
            None,
            None,
            "the call ended with no answer",
        )),
    }
}
