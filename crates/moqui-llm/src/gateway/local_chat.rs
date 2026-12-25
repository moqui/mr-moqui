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

//! Chat on the built-in engine through the gateway (plans/archive/Machine-Learning.md §2.2, §2.11, following §2.6's
//! audio routes; docs/ai/Gateway.md, "Chat on the built-in engine"): `POST /chat/completions` and `POST /responses` for
//! a chat model on the `local` endpoint, so a desktop in client mode, an agent, another node or another server uses
//! this server's small models with its own key, client and quotas.
//!
//! The translation is moqui-ml-api's, which the helper's serve mode shares (plans/archive/Candle-Vulkan.md §6): the request
//! read into an [`Ask`] ([`moqui_ml_api::chat`]), the local protocol's body made of it, and the engine's events written
//! back as the API's answer ([`moqui_ml_api::answer`]). Here is the server's part:
//!
//! - **The model**: whether it is a chat model ([`is_chat_model`]), its context ([`known_context`]) for the output
//!   limit (the request's limit, else the model's `max-output`, else the API's default, at most the model's context),
//!   and its level's options and whether it thinks ([`reason`]).
//! - **The call** goes through the local protocol's own open, so the engine's permits, the endpoint's slot and the
//!   call's bounds apply as to any call; the cache's namespace is the caller's user and client and
//!   [`Ask::conversation`]. A prompt over the model's context (`context_overflow`) is the error 400
//!   `context_length_exceeded`, logged with that status and no usage; a model the engine cannot run is 503
//!   ([`error_reply`]). Each write of a stream is taken within the idle limit and the call's deadline.

use std::time::{Duration, Instant};

use serde_json::Value as Json;

use super::{Kind, Outcome, Reply, Respond};
use crate::conf::{ProtocolId, ReasoningLevel};
use crate::provider::{self, pump, sse, CancelToken, ErrorClass, Finish, HttpCall, ProviderError, ProviderEvent};
use crate::registry::Target;
use crate::usage::Usage;
use moqui_ml_api::answer::{self as api, chat_whole, ChatChunks, Collected, Out, ResponseEvents, Shaper};
pub use moqui_ml_api::chat::{body, read_chat, read_responses, Ask};
use moqui_ml_api::request::Effort;
use moqui_ml_api::ApiError;

/// Whether a model on the built-in engine is a chat model, as its engine says (`fake:chat` for the fake engine); a
/// model the engine cannot tell (or cannot run here) is taken, and its call answers why.
pub fn is_chat_model(target: &Target) -> bool {
    match crate::local::engine_for(&target.model) {
        Ok(engine) => engine.mode(&target.model).is_none_or(|mode| mode == "chat"),
        Err(_) => !crate::local::is_fake(&target.model.name),
    }
}

/// The context of a chat model on the built-in engine without loading it: the engine's once a call told it, else the
/// model's configured context window.
pub fn known_context(target: &Target) -> Option<u64> {
    crate::local::engine_for(&target.model)
        .ok()
        .and_then(|engine| engine.known_context(&target.model))
        .or(target.model.context_window.map(u64::from))
}

/// The level of `ask` and whether the model thinks: the level the request asks for, else the model's `api-config`
/// `enable_thinking` (with no level's options), else the level its feature binds. The model's `<reasoning>` patch for
/// the level goes to its script, as the local protocol gives an agent's call it (Qwen4's `reasoning_effort`), and says
/// whether it thinks; without one, medium or more thinks ([`Ask::reason`]).
pub fn reason(ask: &mut Ask, asked: Option<ReasoningLevel>, bound: Option<ReasoningLevel>, target: &Target) {
    let configured = target
        .model
        .api_config
        .as_ref()
        .and_then(|config| config.get("enable_thinking"))
        .and_then(Json::as_bool);
    let level = match (asked, configured) {
        (Some(level), _) => Some(level),
        (None, Some(on)) => {
            ask.reason(None, None);
            ask.thinking = on;
            return;
        }
        (None, None) => bound,
    };
    let levels: serde_json::Map<String, Json> = target
        .model
        .reasoning
        .iter()
        .map(|(level, patch)| (level.as_str().to_string(), patch.clone()))
        .collect();
    let effort = level.map(|level| match level {
        ReasoningLevel::None => Effort::Off,
        ReasoningLevel::Low => Effort::Low,
        ReasoningLevel::Medium => Effort::Medium,
        ReasoningLevel::High => Effort::High,
        ReasoningLevel::Max => Effort::Max,
    });
    ask.reason(effort, Some(&levels));
}

/// The reply to a call the engine did not answer: a model it cannot run now (not built in, not downloaded) is 503
/// `model_not_available`, a prompt over its context 400 `context_length_exceeded`; the rest as a model server's
/// (`upstream_error`), its detail logged and kept in `LlmCall`.
pub fn error_reply(error: &ProviderError, alias: &str, model_id: &str) -> Reply {
    match error.code.as_deref() {
        Some(code @ ("notBuiltIn" | "notDownloaded")) => {
            tracing::warn!("the gateway's chat of built-in model {model_id} failed: {error}");
            let why = if code == "notBuiltIn" {
                "the built-in engine cannot run it in this server"
            } else {
                "its files are not downloaded yet"
            };
            super::error(
                503,
                "server_error",
                Some("model_not_available"),
                Some("model"),
                &format!("model {alias} is not available now: {why}"),
            )
        }
        _ => super::upstream_error(error, model_id),
    }
}

/// A reply's OpenAI error (its status and `{"error": {...}}` body) as the API's, for the frames of a stream that failed
/// after it started.
fn api_error_of(reply: &Reply) -> ApiError {
    let body: Json = serde_json::from_str(&reply.body).unwrap_or_default();
    let error = &body["error"];
    let text = |key: &str| error.get(key).and_then(Json::as_str);
    ApiError::new(
        reply.status,
        text("type").unwrap_or_default(),
        text("code"),
        text("param"),
        text("message").unwrap_or_default(),
    )
}

/// An event of the local protocol's decoder as the API's: `None` for a finish (the gateway's own, [`Finish`]) and for
/// the events the answer has no part of.
fn api_event(event: ProviderEvent) -> Option<api::Event> {
    Some(match event {
        ProviderEvent::Text { delta, .. } => api::Event::Text(delta),
        ProviderEvent::Reasoning { delta } => api::Event::Reasoning(delta),
        ProviderEvent::ToolStart { call_id, name, .. } => api::Event::ToolStart { id: call_id, name },
        ProviderEvent::ToolArgs { delta, .. } => api::Event::ToolArgs(delta),
        ProviderEvent::ToolEnd { .. } => api::Event::ToolEnd,
        ProviderEvent::Usage(usage) => api::Event::Usage(api_usage(&usage)),
        ProviderEvent::UsageEstimated => api::Event::UsageEstimated,
        ProviderEvent::Finish(_)
        | ProviderEvent::Started { .. }
        | ProviderEvent::Replay(_)
        | ProviderEvent::Declined(_) => return None,
    })
}

/// The usage as the API's.
fn api_usage(usage: &Usage) -> api::Usage {
    api::Usage {
        input: usage.input,
        cached_input: usage.cached_input,
        cache_write: usage.cache_write,
        output: usage.output,
        reasoning: usage.reasoning,
    }
}

/// The API's usage as the log's.
fn usage_of(usage: &api::Usage) -> Usage {
    Usage {
        input: usage.input,
        cached_input: usage.cached_input,
        cache_write: usage.cache_write,
        cache_write_1h: 0,
        cache_write_12h: 0,
        output: usage.output,
        reasoning: usage.reasoning,
    }
}

/// A finish the reply ended with as the API's (a failure, a cancel and a context overflow are the gateway's own, and
/// never reach it).
fn api_finish(finish: &Finish) -> api::Finish {
    match finish {
        Finish::ToolCalls => api::Finish::ToolCalls,
        Finish::Length => api::Finish::Length,
        Finish::ContentFilter => api::Finish::ContentFilter,
        Finish::Refusal => api::Finish::Refusal,
        Finish::Empty => api::Finish::Empty,
        Finish::Stop | Finish::ContextOverflow | Finish::Error(_) | Finish::Canceled => api::Finish::Stop,
    }
}

/// The frames of a stream as they are written: started with the first, each taken within the idle limit and the
/// call's deadline, and kept (up to the content log's limit) for the log.
struct Writer {
    idle: Duration,
    deadline: Instant,
    started: bool,
    logged: String,
}

impl Writer {
    /// Write `frames`; false when the caller is gone or did not take one in time.
    fn send(&mut self, respond: &mut dyn Respond, frames: &[String]) -> bool {
        if frames.is_empty() {
            return true;
        }
        if !self.started {
            if !respond.start() {
                return false;
            }
            self.started = true;
        }
        for frame in frames {
            if self.logged.len() < super::MAX_LOGGED_STREAM {
                self.logged.push_str(frame);
            }
            if !respond.send(frame, (Instant::now() + self.idle).min(self.deadline)) {
                return false;
            }
        }
        true
    }
}

impl super::Upstream<'_> {
    /// A chat on the built-in engine ([`body`] through the local protocol's own open), its events as the caller's API
    /// gives them: whole once the reply ended, or streamed as they come (the stream started with its first piece, so a
    /// call the engine refuses first is an error with its status). A stream that fails after it started ends with an
    /// error frame, not its end.
    pub(super) fn local_chat(
        &self,
        ask: &Ask,
        body: &Json,
        respond: &mut dyn Respond,
        started: Instant,
        cancel: &CancelToken,
    ) -> Outcome {
        let mut outcome = Outcome::default();
        let idle = Duration::from_secs(self.target.endpoint.idle_timeout.max(1));
        let call_deadline = started + self.timeout;
        // the model's info (its tool format and context, which the next call's limit and `/models` use) is asked by the
        // local protocol's chat, within the endpoint's slot and the engine's permit (`crate::local::chat`)
        let limits = pump::Limits::new(idle, Some(call_deadline));
        let call = HttpCall {
            url: format!("local://{}", self.target.endpoint.id),
            headers: Vec::new(),
            body: body.clone(),
        };
        // a refusal before anything was written: its reply, and its status for the log
        let fail = |outcome: &mut Outcome, error: ProviderError| {
            let reply = error_reply(&error, &self.prepared.alias, &self.target.model.id);
            outcome.status = Some(reply.status);
            outcome.reply = Some(reply);
            outcome.error = Some(error);
        };
        let (status, headers, stream) = match provider::open_in_process(self.target, &call, &limits, cancel) {
            Ok(Some(opened)) => opened,
            Ok(None) => {
                outcome.finish = Some("canceled".to_string());
                return outcome;
            }
            Err(error) => {
                fail(&mut outcome, error);
                return outcome;
            }
        };
        let protocol = provider::protocol(ProtocolId::Local);
        if !(200..300).contains(&status) {
            let (text, _) = provider::read_capped(stream, &limits, cancel, provider::MAX_ERROR_BODY);
            let mut error = protocol.classify(status, &headers, &text);
            error.status = Some(status);
            outcome.response = Some(text);
            fail(&mut outcome, error);
            return outcome;
        }
        outcome.status = Some(status);
        let chat = self.prepared.kind == Kind::Chat;
        let streaming = self.prepared.stream;
        let model = self.target.model.name.clone();
        let mut chunks = ChatChunks::new(&model, self.prepared.include_usage);
        let mut events = ResponseEvents::new(&model);
        let mut writer = Writer {
            idle,
            deadline: call_deadline,
            started: false,
            logged: String::new(),
        };
        let mut parser = sse::SseParser::new();
        let mut decoder = protocol.decoder();
        let mut shaper = Shaper::new(ask);
        // the finish is the gateway's (a failure, a cancel, a context overflow); the rest of the events are the API's
        let mut ended: Option<Finish> = None;
        let mut pieces: Vec<Out> = Vec::new();
        let mut first_byte_ms = None;
        let (mut gone, mut failure) = (false, None::<String>);
        // a frame's pieces, written (a stream) or kept (a whole answer); false when the caller is gone
        let mut handle = |frame: &sse::Frame, respond: &mut dyn Respond| -> bool {
            let mut raw = Vec::new();
            decoder.frame(frame, &mut raw);
            let mut outs = Vec::new();
            for event in raw {
                match event {
                    ProviderEvent::Finish(finish) => ended = Some(finish),
                    event => {
                        if let Some(event) = api_event(event) {
                            shaper.push(event, &mut outs);
                        }
                    }
                }
            }
            if outs.is_empty() {
                return true;
            }
            first_byte_ms.get_or_insert(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX));
            if !streaming {
                pieces.extend(outs);
                return true;
            }
            let frames: Vec<String> = outs
                .iter()
                .flat_map(|out| if chat { chunks.piece(out) } else { events.piece(out) })
                .collect();
            writer.send(respond, &frames)
        };
        let end = stream.pump(&limits, cancel, |bytes| {
            let frames = match parser.push(bytes) {
                Ok(frames) => frames,
                Err(problem) => {
                    failure = Some(problem);
                    return false;
                }
            };
            for frame in frames {
                if !handle(&frame, respond) {
                    gone = true;
                    return false;
                }
            }
            true
        });
        if end == pump::End::Done && !gone {
            if let Some(frame) = parser.finish() {
                gone = !handle(&frame, respond);
            }
        }
        outcome.first_byte_ms = first_byte_ms;
        outcome.usage = usage_of(&shaper.usage);
        outcome.estimated = shaper.estimated;
        outcome.output_chars = shaper.output_chars;
        if gone || cancel.is_canceled() || end == pump::End::Canceled {
            outcome.finish = Some("canceled".to_string());
            outcome.response = Some(writer.logged);
            return outcome;
        }
        let ended_badly = match (&end, failure) {
            (_, Some(problem)) => Some(ProviderError::new(ErrorClass::Server, problem)),
            (pump::End::Failed(message), None) => Some(ProviderError::new(ErrorClass::Server, message.clone())),
            (pump::End::Idle, None) => Some(ProviderError::new(
                ErrorClass::Timeout,
                format!("no output from the built-in engine for {} s", idle.as_secs()),
            )),
            (pump::End::Deadline, None) => Some(ProviderError::new(
                ErrorClass::Timeout,
                "the call passed the gateway's timeout",
            )),
            _ => None,
        };
        let finish = match ended_badly {
            Some(error) => Finish::Error(error),
            None => ended.take().unwrap_or_else(|| {
                Finish::Error(ProviderError::new(
                    ErrorClass::Server,
                    "the built-in engine's answer ended before its end",
                ))
            }),
        };
        // a refusal before anything was written is an error with its status (the log's too); after, the stream ends with
        // an error frame (Chat Completions' `data: {"error"}`, Responses' `error` and `response.failed` events)
        let mut refuse = |outcome: &mut Outcome, error: ProviderError, reply: Reply, respond: &mut dyn Respond| {
            if writer.started {
                let error = api_error_of(&reply);
                let frames = if chat { chunks.fail(&error) } else { events.fail(&error) };
                let _ = writer.send(respond, &frames);
                outcome.response = Some(std::mem::take(&mut writer.logged));
            } else {
                outcome.status = Some(reply.status);
                outcome.reply = Some(reply);
            }
            outcome.error = Some(error);
        };
        match finish {
            Finish::Canceled => outcome.finish = Some("canceled".to_string()),
            Finish::Error(error) if error.code.as_deref() == Some("canceled") => {
                outcome.finish = Some("canceled".to_string());
            }
            Finish::Error(error) => {
                let reply = error_reply(&error, &self.prepared.alias, &self.target.model.id);
                refuse(&mut outcome, error, reply, respond);
            }
            Finish::ContextOverflow => {
                // nothing ran: no usage is charged
                outcome.finish = Some("context_overflow".to_string());
                outcome.usage = Usage::default();
                outcome.estimated = false;
                let error = ProviderError::new(
                    ErrorClass::ContextOverflow,
                    "the prompt is over the model's context window",
                );
                refuse(&mut outcome, error, moqui_ml_api::chat::context_error().into(), respond);
            }
            finish => {
                let mut tail = Vec::new();
                shaper.finish = Some(api_finish(&finish));
                shaper.end(&mut tail);
                let finish = shaper.finish.take().unwrap_or(api::Finish::Stop);
                outcome.finish = Some(finish.as_str().to_string());
                let usage = shaper.usage;
                if streaming {
                    let mut frames: Vec<String> = tail
                        .iter()
                        .flat_map(|out| if chat { chunks.piece(out) } else { events.piece(out) })
                        .collect();
                    frames.extend(if chat {
                        chunks.end(&finish, &usage)
                    } else {
                        events.end(&finish, &usage)
                    });
                    if !writer.send(respond, &frames) {
                        outcome.finish = Some("canceled".to_string());
                    }
                    outcome.response = Some(writer.logged);
                } else {
                    pieces.extend(tail);
                    let json = if chat {
                        let mut collected = Collected::default();
                        for piece in &pieces {
                            collected.add(piece);
                        }
                        chat_whole(&model, &collected, &finish, &usage)
                    } else {
                        events.whole(&pieces, &finish, &usage)
                    };
                    outcome.response = Some(json.to_string());
                    outcome.reply = Some(Reply::json(200, &json));
                }
            }
        }
        outcome
    }
}

#[cfg(test)]
#[path = "local_chat_tests.rs"]
mod tests;
