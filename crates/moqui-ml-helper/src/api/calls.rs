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

//! The serve mode's calls on the engine (plans/archive/Candle-Vulkan.md §6, RH2), each on a thread of its own: a session of
//! the model opened within the engine's bounds (its queue, its share for the caller, its admission; a chat's on the
//! session that keeps its conversation's cache), the request sent, and the answer written as moqui-ml-api writes it.
//!
//! - **Read here**: the request (moqui-ml-api's reading of up to 8 MiB of JSON, a transcription's form and its audio's
//!   copy) is read on the call's thread, not the runtime's, and its model found.
//! - **Cancel**: the answer's channel closing (the client went away, or its connection was closed as stalled) gives up
//!   an open's wait in the queue and stops the call: a chat is asked to stop (its script ends with its answer and its
//!   kept cache), the others are stopped. A piece waits for a client reading slowly only until the engine's
//!   `call_timeout` and [`super::Limits::answer_grace`] from when its engine call was sent (not the queue's wait or
//!   the load): then the call is stopped too, so a slow reader holds no session past the call's own time. A streamed
//!   answer is ended as whole ([`Out::End`]) only when its call returned (a chat that failed after its start returns
//!   with its error frame sent); a call stopped at its deadline, a PCM speech that failed, or a panic leaves it
//!   unended.
//! - **Chat**: the request read into moqui-ml-api's `Ask` and its chat body; the script's `info` (its tool format and
//!   context) asked once per model; its tokens read by `ScriptText` into the API's events, shaped and written whole
//!   or as a stream that starts with its first piece. A refusal before the start is an error with its status; after,
//!   the stream ends with the API's error frame.
//! - **Thinking** is the request's effort: the model's options for its level (a catalog entry's `agent.reasoning`, as
//!   Qwen4's `reasoning_effort`) go to its script and say whether it thinks, else medium or more thinks; none asked is
//!   none.
//! - **Speech** in PCM streams as the model speaks; WAV and Ogg Opus are made whole. **Rerank** scores each document
//!   with a classify model's yes or no to the query (P(yes), the reranker's own score). An **image** is made whole,
//!   within a time of its own ([`moqui_ml_proto::IMAGE_TIMEOUT`]), as a PNG that says a model made it.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use moqui_ml::catalog::Mode;
use moqui_ml::session::{
    Chunk, EmbedKind, ErrorKind, Event, OpenBounds, Pcm, Request, Response, Session, SessionError,
};
use moqui_ml_api::answer::{self as api, chat_whole, ChatChunks, Collected, Finish, ResponseEvents, Shaper};
use moqui_ml_api::audio::{self, SpeechFormat, TextFormat};
use moqui_ml_api::chat::{self, Ask};
use moqui_ml_api::edits;
use moqui_ml_api::making::{self, Making};
use moqui_ml_api::request::{self as api_request, Kind};
use moqui_ml_api::rerank::{self, Rerank};
use moqui_ml_api::script::{self, CallIds, Generated, ScriptText};
use moqui_ml_api::{embeddings, ApiError};
use moqui_ml_proto::image;
use serde_json::{json, Map, Value as Json};
use tokio::sync::mpsc;

use super::server::{Cut, Out};
use super::{ChatInfo, Offered, State};

/// How often a call looks whether its client is gone.
const CANCEL_POLL: Duration = Duration::from_millis(25);
/// The rate a speech model gives its samples at.
const TTS_RATE: u32 = 24_000;
/// The rate a transcription is given its samples at.
const STT_RATE: u32 = 16_000;
/// The content type of a streamed chat.
const EVENTS: &str = "text/event-stream";
/// The most seconds of audio a transcription takes.
const MAX_AUDIO_SECONDS: usize = 600;
/// A reranker's instruction, as Qwen3-Reranker's model card gives it, unless the model's settings name a `task`.
const RERANK_TASK: &str = "Given a web search query, retrieve relevant passages that answer the query";

/// A call's request, read.
pub(super) enum Call {
    Api(api_request::Request),
    Rerank(Rerank),
}

impl Call {
    pub(super) fn model(&self) -> &str {
        match self {
            Call::Api(request) => &request.model,
            Call::Rerank(rerank) => &rerank.model,
        }
    }
}

/// A call's side of its answer's channel.
pub(super) struct Reply {
    sender: mpsc::Sender<Out>,
    /// The runtime the answer's connection is on, whose timer a send waits on.
    runtime: tokio::runtime::Handle,
    started: AtomicBool,
    /// Held while a piece of a streamed answer is handed over, with when the last one was: the start goes before the
    /// first, whichever thread writes it.
    wrote: Mutex<Instant>,
    /// A piece was not taken (the client gone, or too slow) or the answer failed: nothing more is sent, and the
    /// stream is not ended as whole.
    broken: AtomicBool,
    /// The longest a piece waits for a client reading slowly, set as each engine call is sent ([`Reply::arm`]): past
    /// it the call is stopped, so a slow reader holds an engine session no longer than the call's own time. A queue's
    /// wait, a model's load and the body's read before it do not count.
    deadline: Mutex<Option<Instant>>,
    /// Told when the call lets its answer go, from which the client has the stall's time to take the rest.
    cut: Arc<Cut>,
    /// [`super::Limits::answer_grace`].
    grace: Duration,
}

impl Reply {
    pub(super) fn new(
        sender: mpsc::Sender<Out>,
        runtime: tokio::runtime::Handle,
        cut: Arc<Cut>,
        grace: Duration,
    ) -> Self {
        Reply {
            sender,
            runtime,
            started: AtomicBool::new(false),
            wrote: Mutex::new(Instant::now()),
            broken: AtomicBool::new(false),
            deadline: Mutex::new(None),
            cut,
            grace,
        }
    }

    /// An engine call of `timeout` is sent now: its pieces wait for the client at most that and the grace.
    fn arm(&self, timeout: Duration) {
        *super::lock(&self.deadline) = Some(Instant::now() + timeout + self.grace);
    }

    /// The client is gone: its connection dropped the answer.
    fn gone(&self) -> bool {
        self.sender.is_closed()
    }

    fn started(&self) -> bool {
        self.started.load(Ordering::SeqCst)
    }

    /// Hands `out` to the answer, waiting for room until the deadline; false (and nothing sent after) when the client
    /// is gone or too slow.
    fn send(&self, out: Out) -> bool {
        if self.broken.load(Ordering::SeqCst) {
            return false;
        }
        let deadline = *super::lock(&self.deadline);
        let sending = self.sender.send(out);
        // the timer is made and waited on inside the runtime's context
        let sent = self.runtime.block_on(async {
            match deadline {
                Some(deadline) => tokio::time::timeout_at(deadline.into(), sending)
                    .await
                    .is_ok_and(|sent| sent.is_ok()),
                None => sending.await.is_ok(),
            }
        });
        if !sent {
            self.broken.store(true, Ordering::SeqCst);
            tracing::debug!("a client went away or took its answer too slowly: its call is stopped");
        }
        sent
    }

    /// The streamed answer failed part way: its body is left unended.
    fn abort(&self) {
        if self.started() {
            self.send(Out::Abort);
            self.broken.store(true, Ordering::SeqCst);
        }
    }

    /// The call is done: a streamed answer is ended as whole, unless it broke.
    fn finish(&self) {
        if self.started() {
            self.send(Out::End);
        }
    }

    /// The whole answer (nothing, once a stream started).
    fn whole(&self, status: u16, content_type: &'static str, body: Bytes) {
        if !self.started() {
            self.send(Out::Whole {
                status,
                content_type,
                body,
            });
        }
    }

    fn json(&self, status: u16, body: &Json) {
        self.whole(status, "application/json", Bytes::from(body.to_string()));
    }

    fn refuse(&self, error: &ApiError) {
        self.json(error.status, &error.json());
    }

    /// `bytes` of a streamed answer of `content_type`, started with the first; false when the client is gone.
    fn data(&self, content_type: &'static str, bytes: Bytes) -> bool {
        let mut wrote = super::lock(&self.wrote);
        self.write(content_type, bytes, &mut wrote)
    }

    fn write(&self, content_type: &'static str, bytes: Bytes, wrote: &mut Instant) -> bool {
        if !self.started.swap(true, Ordering::SeqCst) && !self.send(Out::Start(content_type)) {
            return false;
        }
        let sent = bytes.is_empty() || self.send(Out::Data(bytes));
        *wrote = Instant::now();
        sent
    }

    /// A comment on a stream of events that has said nothing for `quiet`: a model reading a long prompt gives no
    /// token for minutes, and its client, or a proxy between, would take the silence for a lost connection. Nothing
    /// while a piece is being handed over.
    fn keep_alive(&self, quiet: Duration) {
        let Ok(mut wrote) = self.wrote.try_lock() else {
            return;
        };
        if wrote.elapsed() >= quiet {
            self.write(EVENTS, Bytes::from_static(b": working\n\n"), &mut wrote);
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        self.cut.end();
    }
}

pub(super) fn not_found(model: &str) -> ApiError {
    let shown: String = model.chars().take(200).collect();
    ApiError::new(
        404,
        "invalid_request_error",
        Some("model_not_found"),
        Some("model"),
        &format!("The model `{shown}` does not exist or you do not have access to it."),
    )
}

/// A call's request read (`kind`, or rerank when `None`), off the runtime's thread: a JSON body by moqui-ml-api, a
/// transcription's form by [`super::form`].
fn read_call(state: &State, kind: Option<Kind>, content_type: Option<&str>, body: &[u8]) -> Result<Call, ApiError> {
    Ok(match kind {
        None => {
            let fields = api_request::parse_body(body)?;
            Call::Rerank(rerank::read(&Json::Object(fields))?)
        }
        Some(form_kind @ (Kind::Transcriptions | Kind::ImageEdits)) => {
            let content_type = audio::check_form_type(form_kind, content_type)?;
            let text = if form_kind == Kind::ImageEdits {
                edits::FORM
            } else {
                audio::FORM
            };
            let form = super::form::read(content_type, body, text)?;
            let files: Vec<audio::FilePart<'_>> = form
                .files
                .iter()
                .map(|file| audio::FilePart {
                    field_name: &file.field_name,
                    size: file.bytes.len() as u64,
                })
                .collect();
            if form_kind == Kind::ImageEdits {
                edits::check_parts(&form.fields, &files)?;
                let images = form.files.iter().map(|file| body[file.bytes.clone()].to_vec());
                return Ok(Call::Api(edits::read(&form.fields, images.collect())?));
            }
            let file = &form.files[audio::check_parts(&form.fields, &files, state.limits.audio_bytes)?];
            let bytes = body[file.bytes.clone()].to_vec();
            Call::Api(audio::read_transcription(&form.fields, bytes, &file.content_type)?)
        }
        Some(kind) => Call::Api(api_request::prepare(kind, body)?),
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
        Some(Kind::Images | Kind::ImageEdits) => Mode::Image,
    }
}

/// A call's whole life on its own thread: its request read, its model found (the engine's model ids: another is 404
/// `model_not_found`, one of another mode 400 `unsupported_model`) and run, its answer to `reply`.
pub(super) fn serve(
    state: &State,
    kind: Option<Kind>,
    content_type: Option<&str>,
    body: &[u8],
    caller: &str,
    reply: &Reply,
) {
    let call = match read_call(state, kind, content_type, body) {
        Ok(call) => call,
        Err(error) => return reply.refuse(&error),
    };
    let Some(model) = state.model(call.model()) else {
        return reply.refuse(&not_found(call.model()));
    };
    let mode = mode_of(kind);
    if model.spec.mode != mode {
        return reply.refuse(&ApiError::invalid(
            Some("model"),
            "unsupported_model",
            &format!(
                "model {} is a {} model, and this route takes a {} model",
                model.spec.id,
                model.spec.mode.name(),
                mode.name()
            ),
        ));
    }
    run(state, &model, call, caller, reply);
}

/// Runs `call` of `model` for `caller`, its answer to `reply`; a panic is a 500 (or an aborted stream).
fn run(state: &State, model: &Offered, call: Call, caller: &str, reply: &Reply) {
    let ran = catch_unwind(AssertUnwindSafe(|| match call {
        Call::Rerank(rerank) => rerank_call(state, model, &rerank, caller, reply),
        Call::Api(request) => match request.kind {
            Kind::Chat | Kind::Responses => chat_call(state, model, &request, caller, reply),
            Kind::Embeddings => embed_call(state, model, &request, caller, reply),
            Kind::Transcriptions => transcribe_call(state, model, &request, caller, reply),
            Kind::Speech => speech_call(state, model, &request, caller, reply),
            Kind::Images | Kind::ImageEdits => image_call(state, model, &request, caller, reply),
        },
    }));
    match ran {
        Ok(()) => reply.finish(),
        Err(_) => {
            tracing::error!(model = %model.spec.id, "a call panicked");
            if reply.started() {
                reply.abort();
            } else {
                reply.refuse(&server_error("the call failed"));
            }
        }
    }
}

fn server_error(message: &str) -> ApiError {
    ApiError::new(500, "server_error", None, None, message)
}

/// The engine's refusal or failure as the API's: busy 503 `model_busy`, a model that does not fit, load or run here
/// 503 `model_not_available`, a call past its time 504; the rest 500. Its detail (which may name the model's files) is
/// logged, not answered.
fn engine_error(error: &SessionError) -> ApiError {
    let refused = error.refusal_line().unwrap_or_default();
    if let Some(why) = error.request_refusal() {
        return ApiError::invalid(None, "invalid_value", why);
    }
    if let Some(why) = image::refusal(refused) {
        return bad_image(why, "messages");
    }
    if let Some(why) = image::making_refusal(refused) {
        return ApiError::invalid(Some("size"), "invalid_value", why);
    }
    if refused.contains(image::BUSY) {
        return ApiError::new(503, "server_error", Some("model_busy"), None, image::BUSY);
    }
    tracing::warn!(model = %error.model, "a call failed: {error}");
    let model = &error.model;
    match &error.kind {
        ErrorKind::Busy(why) => ApiError::new(
            503,
            "server_error",
            Some("model_busy"),
            None,
            &format!("model {model} is busy ({why}); try again"),
        ),
        ErrorKind::Config(_) | ErrorKind::Admission(_) | ErrorKind::Load(_) => ApiError::new(
            503,
            "server_error",
            Some("model_not_available"),
            Some("model"),
            &format!("model {model} is not available now: it does not fit or did not load"),
        ),
        ErrorKind::Interrupted(_) => ApiError::new(
            504,
            "server_error",
            Some("timeout"),
            None,
            &format!("model {model} did not answer in time"),
        ),
        _ => server_error(&format!("model {model} failed")),
    }
}

/// A session of `model` for `caller`, its open's wait given up when the client is gone.
fn open(
    state: &State,
    model: &Offered,
    caller: &str,
    options: Json,
    affinity: Option<&str>,
    reply: &Reply,
) -> Result<Session, ApiError> {
    let gone = || reply.gone();
    let bounds = OpenBounds {
        wait: None,
        give_up: Some(&gone),
        affinity,
        checked: &[],
    };
    state
        .engine
        .open_bounded(&model.spec, caller, options, bounds)
        .map_err(|error| engine_error(&error))
}

/// Sends `request` on `session` and waits for its response, each chunk to `on_chunk` (false stops the call: asked to,
/// with `ask`); a client that goes away stops it too. A stream of `events` is kept alive while the model says nothing.
fn run_call(
    state: &State,
    session: &Session,
    request: Request,
    reply: &Reply,
    ask: bool,
    events: bool,
    on_chunk: &mut dyn FnMut(Chunk) -> bool,
) -> Result<Response, SessionError> {
    let stop = || {
        if ask {
            session.ask_stop();
        } else {
            session.stop();
        }
    };
    let timeout = match &request {
        Request::GenerateImage { .. } => moqui_ml_proto::IMAGE_TIMEOUT,
        _ => state.engine.config().call_timeout,
    };
    reply.arm(timeout);
    std::thread::scope(|scope| {
        let (done, ended) = std::sync::mpsc::channel::<()>();
        scope.spawn(move || loop {
            match ended.recv_timeout(CANCEL_POLL) {
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if reply.gone() {
                        stop();
                        return;
                    }
                    if events {
                        reply.keep_alive(state.limits.keep_alive);
                    }
                }
                // the call ended (its sender dropped)
                _ => return,
            }
        });
        let mut stopped = false;
        let mut result = None;
        for event in session.send_within(request, timeout) {
            match event {
                Event::Chunk(chunk) => {
                    if !stopped && !on_chunk(chunk) {
                        stopped = true;
                        stop();
                    }
                }
                Event::Done(answered) => {
                    result = Some(answered);
                    break;
                }
            }
        }
        drop(done);
        result.unwrap_or_else(|| {
            Err(SessionError {
                model: session.model().to_string(),
                mode: session.mode(),
                kind: ErrorKind::Closed("the session ended with no response".to_string()),
            })
        })
    })
}

/// The model's chat `info`: asked of `session` once, then kept.
pub(super) fn chat_info(model: &Offered, session: &Session) -> ChatInfo {
    if let Some(info) = super::lock(&model.info).clone() {
        return info;
    }
    match session.call(Request::Info) {
        Ok(Response::Info(info)) => {
            let info = ChatInfo {
                tool_format: info.get("tool_format").and_then(Json::as_str).map(str::to_string),
                context: info.get("context").and_then(Json::as_u64).filter(|tokens| *tokens > 0),
            };
            *super::lock(&model.info) = Some(info.clone());
            info
        }
        Ok(other) => {
            tracing::warn!(model = %model.spec.id, "the chat script's info answered with {}", other.kind());
            ChatInfo::default()
        }
        Err(error) => {
            tracing::warn!(model = %model.spec.id, "the chat script's info did not answer: {error}");
            ChatInfo::default()
        }
    }
}

/// The tokens of `chars` characters of text, estimated (four characters a token).
fn tokens_of(chars: usize) -> u64 {
    (chars as u64).div_ceil(4)
}

/// A chat's answer as it is made: whole once the reply ended, or streamed as it comes.
struct ChatAnswer {
    chat: bool,
    streaming: bool,
    model: String,
    shaper: Shaper,
    chunks: ChatChunks,
    events: ResponseEvents,
    /// A whole answer's pieces.
    pieces: Vec<api::Out>,
    ids: CallIds,
}

impl ChatAnswer {
    /// The pieces of the script's `text` pieces; false when the client is gone.
    fn push(&mut self, pieces: Vec<moqui_ml_api::tool_text::Piece>, reply: &Reply) -> bool {
        let mut raw = Vec::new();
        script::events(pieces, &mut self.ids, &mut raw);
        self.add(raw, reply)
    }

    fn add(&mut self, raw: Vec<api::Event>, reply: &Reply) -> bool {
        let mut outs = Vec::new();
        for event in raw {
            self.shaper.push(event, &mut outs);
        }
        if !self.streaming {
            self.pieces.extend(outs);
            return true;
        }
        let frames = self.frames(&outs);
        self.send(&frames, reply)
    }

    fn frames(&mut self, outs: &[api::Out]) -> Vec<String> {
        outs.iter()
            .flat_map(|out| {
                if self.chat {
                    self.chunks.piece(out)
                } else {
                    self.events.piece(out)
                }
            })
            .collect()
    }

    fn send(&self, frames: &[String], reply: &Reply) -> bool {
        frames.is_empty() || reply.data(EVENTS, Bytes::from(frames.concat()))
    }

    /// A refusal: an error with its status before the stream started, its error frame after.
    fn fail(&mut self, error: &ApiError, reply: &Reply) {
        if reply.started() {
            let frames = if self.chat {
                self.chunks.fail(error)
            } else {
                self.events.fail(error)
            };
            self.send(&frames, reply);
        } else {
            reply.refuse(error);
        }
    }

    /// The end: the rest of the pieces, the finish and the usage.
    fn end(mut self, finish: Finish, reply: &Reply) {
        let mut tail = Vec::new();
        self.shaper.finish = Some(finish);
        self.shaper.end(&mut tail);
        let finish = self.shaper.finish.take().unwrap_or(Finish::Stop);
        let usage = self.shaper.usage;
        if self.streaming {
            let mut frames = self.frames(&tail);
            frames.extend(if self.chat {
                self.chunks.end(&finish, &usage)
            } else {
                self.events.end(&finish, &usage)
            });
            self.send(&frames, reply);
            return;
        }
        self.pieces.extend(tail);
        let json = if self.chat {
            let mut collected = Collected::default();
            for piece in &self.pieces {
                collected.add(piece);
            }
            chat_whole(&self.model, &collected, &finish, &usage)
        } else {
            self.events.whole(&self.pieces, &finish, &usage)
        };
        reply.json(200, &json);
    }
}

/// The refusal of a request for an image of it.
fn bad_image(why: &str, field: &str) -> ApiError {
    ApiError::invalid(Some(field), "invalid_image", why)
}

/// `POST /v1/chat/completions` and `POST /v1/responses`.
fn chat_call(state: &State, model: &Offered, request: &api_request::Request, caller: &str, reply: &Reply) {
    let read: Result<Ask, ApiError> = match request.kind {
        Kind::Chat => chat::read_chat(&request.fields),
        _ => chat::read_responses(&request.fields),
    };
    let mut ask = match read {
        Ok(ask) => ask,
        Err(error) => return reply.refuse(&error),
    };
    let field = chat::messages_field(request.kind);
    if !ask.images.is_empty() {
        // a sound is the model's own to hear or refuse
        if !model.sees && ask.images.len() > ask.sounds {
            return reply.refuse(&ApiError::invalid(
                Some(field),
                "unsupported_content",
                &format!(
                    "model {} sees no images here: its vision file is not downloaded (moqui-ml-helper pull --vision), or \
                     is turned off, or it has none",
                    model.spec.id
                ),
            ));
        }
        if let Err(why) = image::check(ask.images.iter().map(Vec::len)) {
            return reply.refuse(&bad_image(&why, field));
        }
    }
    ask.reason(request.effort, model.reasoning.as_ref());
    let conversation = ask.conversation();
    // the engine's session that keeps this conversation's cache, as the chat body's `cache` names it
    let affinity = format!("{caller}\n{conversation}");
    let session = match open(state, model, caller, json!({}), Some(&affinity), reply) {
        Ok(session) => session,
        Err(error) => return reply.refuse(&error),
    };
    let info = chat_info(model, &session);
    ask.max_tokens = chat::output_limit(api_request::asked_output(&request.fields), None, info.context);
    let mut body = chat::body(&ask, &model.spec.id, caller, &conversation);
    let (messages, options) = (body["messages"].take(), body["options"].take());
    let mut text = ScriptText::new(info.tool_format.as_deref(), &options);
    let mut answer = ChatAnswer {
        chat: request.kind == Kind::Chat,
        streaming: request.stream,
        model: model.spec.id.clone(),
        shaper: Shaper::new(&ask),
        chunks: ChatChunks::new(&model.spec.id, request.include_usage),
        events: ResponseEvents::new(&model.spec.id),
        pieces: Vec::new(),
        ids: CallIds::new(),
    };
    let generate = Request::Generate {
        messages,
        options,
        images: std::mem::take(&mut ask.images),
    };
    let result = run_call(state, &session, generate, reply, true, request.stream, &mut |chunk| {
        let Chunk::Token { token } = chunk else {
            return true;
        };
        let token = match token {
            Json::String(token) => token,
            other => other.to_string(),
        };
        let mut pieces = Vec::new();
        text.push(&token, &mut pieces);
        pieces.is_empty() || answer.push(pieces, reply)
    });
    match result {
        Ok(Response::Generated { result, .. }) => {
            let generated = Generated::of(&result);
            if generated.finish == "context_overflow" {
                return answer.fail(&chat::context_error(), reply);
            }
            let mut pieces = Vec::new();
            text.finish(&mut pieces);
            answer.push(pieces, reply);
            answer.add(vec![api::Event::Usage(generated.usage())], reply);
            let finish = script::finish_of(text.finish_reason(&generated.finish));
            answer.end(finish, reply);
        }
        Ok(other) => answer.fail(&unexpected(model, &other), reply),
        Err(error) => {
            let refused = match error.refusal_line().and_then(image::refusal) {
                Some(why) => bad_image(why, field),
                None => engine_error(&error),
            };
            answer.fail(&refused, reply);
        }
    }
}

fn unexpected(model: &Offered, response: &Response) -> ApiError {
    tracing::warn!(model = %model.spec.id, "the model answered with {}", response.kind());
    server_error(&format!("model {} gave an answer of another kind", model.spec.id))
}

/// `POST /v1/embeddings`.
fn embed_call(state: &State, model: &Offered, request: &api_request::Request, caller: &str, reply: &Reply) {
    let ask = match embeddings::read(&Json::Object(request.fields.clone())) {
        Ok(ask) => ask,
        Err(error) => return reply.refuse(&error),
    };
    let session = match open(state, model, caller, json!({}), None, reply) {
        Ok(session) => session,
        Err(error) => return reply.refuse(&error),
    };
    let chars: usize = ask.texts.iter().map(|text| text.chars().count()).sum();
    let embed = Request::Embed {
        texts: ask.texts.clone(),
        kind: EmbedKind::Document,
    };
    match run_call(state, &session, embed, reply, false, false, &mut |_| true) {
        Ok(Response::Embeddings(vectors)) => {
            let size = vectors.first().map_or(0, Vec::len);
            match embeddings::check_dimensions(&ask, size, &model.spec.id) {
                Ok(()) => reply.json(
                    200,
                    &embeddings::answer(&model.spec.id, vectors, ask.base64, tokens_of(chars)),
                ),
                Err(error) => reply.refuse(&error),
            }
        }
        Ok(other) => reply.refuse(&unexpected(model, &other)),
        Err(error) => reply.refuse(&engine_error(&error)),
    }
}

/// The engine's transcript as the API's, a script's whole text as one segment when it gave no segments.
fn api_transcript(transcript: moqui_ml::session::Transcript) -> audio::Transcript {
    let text = transcript.text;
    let mut segments: Vec<audio::Segment> = transcript
        .segments
        .into_iter()
        .map(|segment| audio::Segment {
            start: segment.start as f32,
            end: segment.end as f32,
            text: segment.text,
            words: segment
                .words
                .into_iter()
                .map(|word| audio::Word {
                    start: word.start as f32,
                    end: word.end as f32,
                    text: word.text,
                })
                .collect(),
        })
        .collect();
    if segments.is_empty() {
        if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
            segments.push(audio::Segment {
                start: 0.0,
                end: 0.0,
                text,
                words: Vec::new(),
            });
        }
    }
    audio::Transcript {
        language: transcript.language,
        segments,
    }
}

/// `POST /v1/audio/transcriptions`: WAV or Ogg Opus, decoded to 16 kHz, at most ten minutes.
fn transcribe_call(state: &State, model: &Offered, request: &api_request::Request, caller: &str, reply: &Reply) {
    let unreadable = |why: &str| {
        ApiError::invalid(
            Some("file"),
            "invalid_value",
            &format!("the built-in engine reads WAV or Ogg Opus audio{why}"),
        )
    };
    let Some(audio) = request.audio.as_ref().filter(|audio| audio.local_readable()) else {
        return reply.refuse(&unreadable(""));
    };
    let pcm = match moqui_audio::decode::decode_f32(&audio.bytes, STT_RATE, MAX_AUDIO_SECONDS) {
        Ok(pcm) => pcm,
        Err(problem) => return reply.refuse(&unreadable(&format!(": {problem}"))),
    };
    let seconds = pcm.len() as f32 / STT_RATE as f32;
    let format = TextFormat::of(&request.fields);
    let words = audio::wants_words(&request.fields);
    let language = request.fields.get("language").and_then(Json::as_str);
    let session = match open(state, model, caller, json!({}), None, reply) {
        Ok(session) => session,
        Err(error) => return reply.refuse(&error),
    };
    let transcribe = Request::Transcribe {
        pcm: Pcm::F32(pcm),
        language: language.map(str::to_string),
        timestamps: words,
    };
    match run_call(state, &session, transcribe, reply, false, false, &mut |_| true) {
        Ok(Response::Transcript(transcript)) => {
            let json = audio::transcript_json(&api_transcript(transcript), seconds, format, words, language);
            match audio::transcription_text(&json, format) {
                Some(text) => reply.whole(200, "text/plain; charset=utf-8", Bytes::from(text)),
                None => reply.json(200, &json),
            }
        }
        Ok(other) => reply.refuse(&unexpected(model, &other)),
        Err(error) => reply.refuse(&engine_error(&error)),
    }
}

/// 24 kHz samples in -1..1 as 16-bit little-endian bytes.
fn pcm_bytes(pcm: &[f32]) -> Bytes {
    pcm.iter()
        .flat_map(|sample| moqui_audio::to_i16(*sample).to_le_bytes())
        .collect::<Vec<u8>>()
        .into()
}

/// `POST /v1/audio/speech`: PCM streamed as the model speaks; WAV and Ogg Opus made whole.
fn speech_call(state: &State, model: &Offered, request: &api_request::Request, caller: &str, reply: &Reply) {
    let format = match SpeechFormat::parse(request.fields.get("response_format")) {
        Ok(format) if format.local() => format,
        Ok(_) => {
            return reply.refuse(&ApiError::invalid(
                Some("response_format"),
                "unsupported_value",
                "the built-in engine speaks wav, pcm or opus",
            ))
        }
        Err(error) => return reply.refuse(&error),
    };
    let speech = audio::Speech::of(&request.fields);
    let session = match open(state, model, caller, json!({}), None, reply) {
        Ok(session) => session,
        Err(error) => return reply.refuse(&error),
    };
    let speak = Request::Speak {
        text: speech.text.to_string(),
        voice: speech.voice.map(str::to_string),
        rate: speech.speed.map(f64::from),
    };
    let mut samples: Vec<i16> = Vec::new();
    let spoken = run_call(state, &session, speak, reply, false, false, &mut |chunk| {
        let Chunk::Frame { pcm, .. } = chunk else {
            return true;
        };
        if format == SpeechFormat::Pcm {
            return reply.data(format.content_type(), pcm_bytes(&pcm));
        }
        samples.extend(pcm.iter().map(|sample| moqui_audio::to_i16(*sample)));
        true
    });
    match spoken {
        Ok(Response::Spoken { .. }) => match format {
            // no frame at all: an empty body
            SpeechFormat::Pcm => {
                reply.data(format.content_type(), Bytes::new());
            }
            SpeechFormat::Opus => {
                let pcm48 = moqui_audio::resample::resample(&samples, TTS_RATE, 48_000);
                match moqui_audio::ogg::encode_opus(&pcm48, (moqui_ml_api::serial() & 0xffff_ffff) as u32) {
                    Ok(bytes) => reply.whole(200, format.content_type(), Bytes::from(bytes)),
                    Err(problem) => {
                        tracing::warn!(model = %model.spec.id, "the speech was not encoded: {problem}");
                        reply.refuse(&server_error("the speech was not encoded"));
                    }
                }
            }
            _ => reply.whole(
                200,
                format.content_type(),
                Bytes::from(moqui_audio::wav::write(&samples, TTS_RATE)),
            ),
        },
        Ok(other) if !reply.started() => reply.refuse(&unexpected(model, &other)),
        Err(error) if !reply.started() => reply.refuse(&engine_error(&error)),
        // the audio so far went out: the body is left unended, so it is not taken as whole
        _ => reply.abort(),
    }
}

/// `POST /v1/images/generations` and `/v1/images/edits`: one image, made whole.
fn image_call(state: &State, model: &Offered, request: &api_request::Request, caller: &str, reply: &Reply) {
    let ask = Making::of(&request.fields, &request.images);
    let session = match open(state, model, caller, json!({}), None, reply) {
        Ok(session) => session,
        Err(error) => return reply.refuse(&error),
    };
    let mut options = Map::new();
    for (name, value) in [("width", ask.width), ("height", ask.height), ("seed", ask.seed)] {
        if let Some(value) = value {
            options.insert(name.to_string(), json!(value));
        }
    }
    let generate = Request::GenerateImage {
        prompt: ask.prompt.to_string(),
        options: Json::Object(options),
        images: ask.images.to_vec(),
    };
    match run_call(state, &session, generate, reply, false, false, &mut |_| !reply.gone()) {
        // the client went away
        Ok(Response::Image { stopped: true, .. }) => {}
        Ok(Response::Image {
            pixels,
            width,
            height,
            result,
            ..
        }) => {
            let seed = result["seed"].as_u64().and_then(|seed| u32::try_from(seed).ok());
            let mark = making::Mark {
                model: &model.spec.id,
                seed,
            };
            match making::png(&pixels, width, height, &mark) {
                Ok(png) => {
                    let tokens = result["tokens"].as_u64().unwrap_or(0);
                    reply.json(200, &making::answer(&png, width, height, seed, tokens));
                }
                Err(problem) => {
                    tracing::warn!(model = %model.spec.id, "{problem}");
                    reply.refuse(&server_error("the image was not encoded"));
                }
            }
        }
        Ok(other) => reply.refuse(&unexpected(model, &other)),
        Err(error) => reply.refuse(&image_error(&error)),
    }
}

/// [`engine_error`] of an image, naming the image to edit when that is what was refused.
fn image_error(error: &SessionError) -> ApiError {
    let refused = error.refusal_line().unwrap_or_default();
    match (image::refusal(refused), image::making_refusal(refused)) {
        (Some(why), _) => bad_image(why, "image"),
        (_, Some(why)) if why.contains("images") => ApiError::invalid(Some("image"), "invalid_value", why),
        _ => engine_error(error),
    }
}

/// `POST /v1/rerank`: each document's P(yes) to the query, of a classify model's yes or no.
fn rerank_call(state: &State, model: &Offered, rerank: &Rerank, caller: &str, reply: &Reply) {
    let mut options = json!({"instruction": rerank.query});
    if model.spec.settings.get("task").is_none() {
        options["task"] = json!(RERANK_TASK);
    }
    let session = match open(state, model, caller, options, None, reply) {
        Ok(session) => session,
        Err(error) => return reply.refuse(&error),
    };
    let mut scores = Vec::with_capacity(rerank.documents.len());
    for document in &rerank.documents {
        if reply.gone() {
            return;
        }
        let classify = Request::Classify {
            text: document.clone(),
            labels: Vec::new(),
            schema: Some(json!({"type": "boolean"})),
        };
        match run_call(state, &session, classify, reply, false, false, &mut |_| true) {
            Ok(Response::Classification(classification)) => {
                let yes = classification.scores.get("yes").copied().unwrap_or(f64::NAN);
                scores.push(yes as f32);
            }
            Ok(other) => return reply.refuse(&unexpected(model, &other)),
            Err(error) => return reply.refuse(&engine_error(&error)),
        }
    }
    let tokens = tokens_of(rerank.prompt_chars + rerank.query.chars().count() * rerank.documents.len());
    match rerank::answer(&model.spec.id, rerank, &scores, tokens) {
        Ok(json) => reply.json(200, &json),
        Err(error) => reply.refuse(&error),
    }
}
