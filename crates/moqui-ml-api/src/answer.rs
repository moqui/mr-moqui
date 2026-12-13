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

//! The engine's events written as the API's answer (plans/archive/Machine-Learning.md §2.11; docs/ai/Gateway.md, "Chat
//! on the built-in engine").
//!
//! - **The events** ([`Event`]) are what an engine's chat gives: text, reasoning, tool calls (read out of the model's
//!   text by [`crate::tool_text::ToolText`]), the usage and the finish.
//! - **The reply** ([`Shaper`]) is those events as the caller's API gives them: Chat Completions' message or
//!   `chat.completion.chunk` deltas ([`ChatChunks`]), Responses' output items or its events ([`ResponseEvents`]).
//!   Reasoning (Qwen3's `<think>`) is `reasoning_content` in Chat Completions (as llama.cpp, vLLM and DeepSeek give it)
//!   and a `reasoning` item in Responses. Without `parallel_tool_calls` only the first call is kept. A required call
//!   ([`crate::chat::Ask::forced`]) is read out of the JSON its grammar held the reply to. The finish: `stop`, `length`
//!   (Responses: `incomplete`, `max_output_tokens`), `tool_calls`. A stream that fails after it started ends with Chat
//!   Completions' error frame, or Responses' `error` and `response.failed` events ([`ResponseEvents::fail`]).

use serde_json::{json, Value as Json};

use crate::chat::Ask;
use crate::{new_id, now_seconds, ApiError};

/// The tokens of a call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub input: u64,
    /// Of the input, what the model's kept cache already had.
    pub cached_input: u64,
    pub cache_write: u64,
    pub output: u64,
    /// Of the output, the reasoning's.
    pub reasoning: u64,
}

impl Usage {
    pub fn total(&self) -> u64 {
        self.input.saturating_add(self.output)
    }
}

/// How a reply ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finish {
    Stop,
    ToolCalls,
    /// The output limit cut the reply.
    Length,
    ContentFilter,
    /// The model declined.
    Refusal,
    /// No text and no tool call.
    Empty,
}

impl Finish {
    pub fn as_str(self) -> &'static str {
        match self {
            Finish::Stop => "stop",
            Finish::ToolCalls => "tool_calls",
            Finish::Length => "length",
            Finish::ContentFilter => "content_filter",
            Finish::Refusal => "refusal",
            Finish::Empty => "empty",
        }
    }
}

/// What an engine's chat gives, as it comes.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Text(String),
    Reasoning(String),
    /// A call starts: its id and its tool.
    ToolStart {
        id: String,
        name: String,
    },
    /// More of the call's arguments (JSON text).
    ToolArgs(String),
    ToolEnd,
    Usage(Usage),
    /// The usage is the engine's estimate (the caller stopped the reply).
    UsageEstimated,
    Finish(Finish),
}

/// A piece of the reply as the caller gets it.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Reasoning(String),
    Text(String),
    /// A call starts: its index in the reply, its id and its tool.
    Call {
        index: u32,
        id: String,
        name: String,
    },
    /// More of a call's arguments (JSON text).
    Args {
        index: u32,
        delta: String,
    },
}

/// What the reply has been.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Collected {
    pub text: String,
    pub reasoning: String,
    /// Each call's id, tool and arguments.
    pub calls: Vec<(String, String, String)>,
}

impl Collected {
    pub fn add(&mut self, out: &Out) {
        match out {
            Out::Reasoning(delta) => self.reasoning.push_str(delta),
            Out::Text(delta) => self.text.push_str(delta),
            Out::Call { id, name, .. } => self.calls.push((id.clone(), name.clone(), String::new())),
            Out::Args { delta, .. } => {
                if let Some(call) = self.calls.last_mut() {
                    call.2.push_str(delta);
                }
            }
        }
    }
}

/// Reads the engine's events into the reply's pieces: a required call read out of its JSON text at the end, the calls
/// after the first left out without parallel calls, the usage and the finish kept.
#[derive(Debug)]
pub struct Shaper {
    forced: bool,
    parallel: bool,
    /// A required call's text, held to the end.
    held: String,
    /// The calls passed on, and the index of the one being passed on (`None` while one is left out).
    calls: u32,
    passing: Option<u32>,
    pub usage: Usage,
    pub estimated: bool,
    pub finish: Option<Finish>,
    /// The characters of the output (for an estimate when no usage came).
    pub output_chars: usize,
}

impl Shaper {
    pub fn new(ask: &Ask) -> Self {
        Self {
            forced: ask.forced(),
            parallel: ask.parallel,
            held: String::new(),
            calls: 0,
            passing: None,
            usage: Usage::default(),
            estimated: false,
            finish: None,
            output_chars: 0,
        }
    }

    /// The pieces of one event.
    pub fn push(&mut self, event: Event, out: &mut Vec<Out>) {
        match event {
            Event::Text(delta) => {
                self.output_chars += delta.chars().count();
                if self.forced {
                    self.held.push_str(&delta);
                } else if !delta.is_empty() {
                    out.push(Out::Text(delta));
                }
            }
            Event::Reasoning(delta) => {
                self.output_chars += delta.chars().count();
                if !delta.is_empty() {
                    out.push(Out::Reasoning(delta));
                }
            }
            Event::ToolStart { id: call_id, name } => {
                self.output_chars += name.chars().count();
                if self.parallel || self.calls == 0 {
                    let index = self.calls;
                    self.calls += 1;
                    self.passing = Some(index);
                    out.push(Out::Call {
                        index,
                        id: call_id,
                        name,
                    });
                } else {
                    self.passing = None;
                }
            }
            Event::ToolArgs(delta) => {
                self.output_chars += delta.chars().count();
                if let Some(index) = self.passing {
                    out.push(Out::Args { index, delta });
                }
            }
            Event::ToolEnd => self.passing = None,
            Event::Usage(usage) => self.usage = usage,
            Event::UsageEstimated => self.estimated = true,
            Event::Finish(finish) => self.finish = Some(finish),
        }
    }

    /// The end of the events: a required call read out of the text held (as text when it is not one, a reply cut by its
    /// limit), and the finish as the caller's API says it.
    pub fn end(&mut self, out: &mut Vec<Out>) {
        if self.forced && !self.held.is_empty() {
            let held = std::mem::take(&mut self.held);
            let call = serde_json::from_str::<Json>(held.trim()).ok().and_then(|value| {
                let name = value.get("name")?.as_str()?.to_string();
                let arguments = value.get("arguments").filter(|args| args.is_object())?.to_string();
                Some((name, arguments))
            });
            match call {
                Some((name, arguments)) => {
                    out.push(Out::Call {
                        index: 0,
                        id: format!("call_{:x}", crate::serial() & 0xffff_ffff_ffff),
                        name,
                    });
                    out.push(Out::Args {
                        index: 0,
                        delta: arguments,
                    });
                    self.calls = 1;
                }
                None => out.push(Out::Text(held)),
            }
        }
        if self.calls > 0 && matches!(self.finish, Some(Finish::Stop | Finish::Empty) | None) {
            self.finish = Some(Finish::ToolCalls);
        }
        if matches!(self.finish, Some(Finish::ToolCalls)) && self.calls == 0 {
            self.finish = Some(Finish::Stop);
        }
    }
}

/// The finish reason of Chat Completions.
pub fn chat_finish(finish: &Finish) -> &'static str {
    match finish {
        Finish::ToolCalls => "tool_calls",
        Finish::Length => "length",
        Finish::ContentFilter => "content_filter",
        _ => "stop",
    }
}

/// The usage of Chat Completions: the prompt (with what the model's kept cache already had) and the reply (with its
/// reasoning).
pub fn chat_usage(usage: &Usage) -> Json {
    json!({
        "prompt_tokens": usage.input,
        "completion_tokens": usage.output,
        "total_tokens": usage.total(),
        "prompt_tokens_details": {"cached_tokens": usage.cached_input},
        "completion_tokens_details": {"reasoning_tokens": usage.reasoning},
    })
}

/// The usage of Responses.
pub fn responses_usage(usage: &Usage) -> Json {
    json!({
        "input_tokens": usage.input,
        "input_tokens_details": {"cached_tokens": usage.cached_input},
        "output_tokens": usage.output,
        "output_tokens_details": {"reasoning_tokens": usage.reasoning},
        "total_tokens": usage.total(),
    })
}

/// A whole Chat Completions answer.
pub fn chat_whole(model: &str, collected: &Collected, finish: &Finish, usage: &Usage) -> Json {
    let mut message = json!({
        "role": "assistant",
        "content": if collected.text.is_empty() && !collected.calls.is_empty() { Json::Null } else { json!(collected.text) },
        "refusal": null,
    });
    if !collected.reasoning.is_empty() {
        message["reasoning_content"] = json!(collected.reasoning);
    }
    if !collected.calls.is_empty() {
        message["tool_calls"] = collected
            .calls
            .iter()
            .map(|(id, name, arguments)| {
                json!({"id": id, "type": "function", "function": {"name": name, "arguments": arguments}})
            })
            .collect();
    }
    json!({
        "id": new_id("chatcmpl-"),
        "object": "chat.completion",
        "created": now_seconds(),
        "model": model,
        "choices": [{"index": 0, "message": message, "logprobs": null, "finish_reason": chat_finish(finish)}],
        "usage": chat_usage(usage),
    })
}

/// A Chat Completions stream's chunks.
#[derive(Debug)]
pub struct ChatChunks {
    id: String,
    created: i64,
    model: String,
    started: bool,
    /// `stream_options.include_usage`: the usage chunk at the end, and `"usage": null` on the others (as OpenAI's).
    include_usage: bool,
}

impl ChatChunks {
    pub fn new(model: &str, include_usage: bool) -> Self {
        Self {
            id: new_id("chatcmpl-"),
            created: now_seconds(),
            model: model.to_string(),
            started: false,
            include_usage,
        }
    }

    /// A chunk as its SSE frame.
    fn chunk(&self, choices: Json, usage: Option<Json>) -> String {
        let mut chunk = json!({
            "id": self.id,
            "object": "chat.completion.chunk",
            "created": self.created,
            "model": self.model,
            "choices": choices,
        });
        if let Some(usage) = usage {
            chunk["usage"] = usage;
        } else if self.include_usage {
            chunk["usage"] = Json::Null;
        }
        format!("data: {chunk}\n\n")
    }

    fn delta(&self, delta: Json, finish: Option<&str>) -> String {
        self.chunk(
            json!([{"index": 0, "delta": delta, "logprobs": null, "finish_reason": finish}]),
            None,
        )
    }

    /// The role's chunk, first.
    fn begin(&mut self, out: &mut Vec<String>) {
        if !self.started {
            self.started = true;
            out.push(self.delta(json!({"role": "assistant", "content": ""}), None));
        }
    }

    /// The frames of a piece (the role's first).
    pub fn piece(&mut self, piece: &Out) -> Vec<String> {
        let mut out = Vec::new();
        self.begin(&mut out);
        let delta = match piece {
            Out::Reasoning(delta) => json!({"reasoning_content": delta}),
            Out::Text(delta) => json!({"content": delta}),
            Out::Call { index, id, name } => json!({"tool_calls": [{"index": index, "id": id, "type": "function",
                "function": {"name": name, "arguments": ""}}]}),
            Out::Args { index, delta } => json!({"tool_calls": [{"index": index, "function": {"arguments": delta}}]}),
        };
        out.push(self.delta(delta, None));
        out
    }

    /// The last frame of a stream that failed after it started, as OpenAI's: `error`'s body as its data, and no
    /// `[DONE]`, so the caller's client raises it rather than taking the reply as whole.
    pub fn fail(&self, error: &ApiError) -> Vec<String> {
        vec![format!("data: {}\n\n", error.json())]
    }

    /// The last frames: the finish, the usage when the caller asked for it, and `[DONE]`.
    pub fn end(&mut self, finish: &Finish, usage: &Usage) -> Vec<String> {
        let mut out = Vec::new();
        self.begin(&mut out);
        out.push(self.delta(json!({}), Some(chat_finish(finish))));
        if self.include_usage {
            out.push(self.chunk(json!([]), Some(chat_usage(usage))));
        }
        out.push("data: [DONE]\n\n".to_string());
        out
    }
}

/// An item of a Responses output being made.
#[derive(Debug)]
enum Item {
    Reasoning {
        id: String,
        text: String,
    },
    Message {
        id: String,
        text: String,
    },
    Call {
        id: String,
        call_id: String,
        name: String,
        arguments: String,
    },
}

/// A Responses answer, whole or as its stream's events (`response.created` to `response.completed`).
#[derive(Debug)]
pub struct ResponseEvents {
    id: String,
    created: i64,
    model: String,
    sequence: u64,
    /// The items done.
    done: Vec<Json>,
    open: Option<Item>,
    started: bool,
}

impl ResponseEvents {
    pub fn new(model: &str) -> Self {
        Self {
            id: new_id("resp_"),
            created: now_seconds(),
            model: model.to_string(),
            sequence: 0,
            done: Vec::new(),
            open: None,
            started: false,
        }
    }

    /// The response object: its status, the items done, and its usage when it ended.
    pub fn response(&self, status: &str, incomplete: Option<&str>, usage: Option<&Usage>) -> Json {
        json!({
            "id": self.id,
            "object": "response",
            "created_at": self.created,
            "status": status,
            "model": self.model,
            "output": self.done,
            "incomplete_details": incomplete.map(|reason| json!({"reason": reason})),
            "error": null,
            "store": false,
            "usage": usage.map(responses_usage),
        })
    }

    /// An event as its SSE frame, named by its type as OpenAI's are.
    fn event(&mut self, kind: &str, fields: Json) -> String {
        let mut event = json!({"type": kind, "sequence_number": self.sequence});
        self.sequence += 1;
        if let (Json::Object(event), Json::Object(fields)) = (&mut event, fields) {
            event.extend(fields);
        }
        format!("event: {kind}\ndata: {event}\n\n")
    }

    fn begin(&mut self, out: &mut Vec<String>) {
        if !self.started {
            self.started = true;
            let response = self.response("in_progress", None, None);
            out.push(self.event("response.created", json!({"response": response})));
            out.push(self.event("response.in_progress", json!({"response": response})));
        }
    }

    fn item_json(item: &Item, status: &str) -> Json {
        match item {
            Item::Reasoning { id, text } => json!({"type": "reasoning", "id": id, "summary": [],
                "content": [{"type": "reasoning_text", "text": text}]}),
            Item::Message { id, text } => json!({"type": "message", "id": id, "status": status, "role": "assistant",
                "content": [{"type": "output_text", "text": text, "annotations": []}]}),
            Item::Call {
                id,
                call_id,
                name,
                arguments,
            } => json!({"type": "function_call", "id": id, "call_id": call_id, "name": name,
                "arguments": arguments, "status": status}),
        }
    }

    /// Closes the open item: its `.done` events and `response.output_item.done`.
    fn close(&mut self, out: &mut Vec<String>) {
        let Some(item) = self.open.take() else { return };
        let index = self.done.len();
        match &item {
            Item::Reasoning { id, text } => {
                out.push(self.event(
                    "response.reasoning_text.done",
                    json!({"item_id": id, "output_index": index,
                    "content_index": 0, "text": text}),
                ));
            }
            Item::Message { id, text } => {
                out.push(self.event(
                    "response.output_text.done",
                    json!({"item_id": id, "output_index": index,
                    "content_index": 0, "text": text}),
                ));
                out.push(self.event(
                    "response.content_part.done",
                    json!({"item_id": id, "output_index": index,
                    "content_index": 0, "part": {"type": "output_text", "text": text, "annotations": []}}),
                ));
            }
            Item::Call { id, arguments, .. } => {
                out.push(self.event(
                    "response.function_call_arguments.done",
                    json!({"item_id": id, "output_index": index, "arguments": arguments}),
                ));
            }
        }
        let json = Self::item_json(&item, "completed");
        out.push(self.event(
            "response.output_item.done",
            json!({"output_index": index, "item": json}),
        ));
        self.done.push(json);
    }

    /// Opens `item` (closing the one before): `response.output_item.added`, and a message's content part.
    fn open(&mut self, item: Item, out: &mut Vec<String>) {
        self.close(out);
        let index = self.done.len();
        let json = Self::item_json(&item, "in_progress");
        out.push(self.event(
            "response.output_item.added",
            json!({"output_index": index, "item": json}),
        ));
        if let Item::Message { id, .. } = &item {
            out.push(self.event(
                "response.content_part.added",
                json!({"item_id": id, "output_index": index,
                "content_index": 0, "part": {"type": "output_text", "text": "", "annotations": []}}),
            ));
        }
        self.open = Some(item);
    }

    /// The events of a piece (the response's first).
    pub fn piece(&mut self, piece: &Out) -> Vec<String> {
        let mut out = Vec::new();
        self.begin(&mut out);
        let index = self.done.len();
        match piece {
            Out::Reasoning(delta) => {
                if !matches!(self.open, Some(Item::Reasoning { .. })) {
                    self.open(
                        Item::Reasoning {
                            id: new_id("rs_"),
                            text: String::new(),
                        },
                        &mut out,
                    );
                }
                let index = self.done.len();
                if let Some(Item::Reasoning { id, text }) = &mut self.open {
                    text.push_str(delta);
                    let id = id.clone();
                    out.push(self.event(
                        "response.reasoning_text.delta",
                        json!({"item_id": id,
                        "output_index": index, "content_index": 0, "delta": delta}),
                    ));
                }
            }
            Out::Text(delta) => {
                if !matches!(self.open, Some(Item::Message { .. })) {
                    self.open(
                        Item::Message {
                            id: new_id("msg_"),
                            text: String::new(),
                        },
                        &mut out,
                    );
                }
                let index = self.done.len();
                if let Some(Item::Message { id, text }) = &mut self.open {
                    text.push_str(delta);
                    let id = id.clone();
                    out.push(self.event(
                        "response.output_text.delta",
                        json!({"item_id": id,
                        "output_index": index, "content_index": 0, "delta": delta}),
                    ));
                }
            }
            Out::Call { id, name, .. } => {
                self.open(
                    Item::Call {
                        id: new_id("fc_"),
                        call_id: id.clone(),
                        name: name.clone(),
                        arguments: String::new(),
                    },
                    &mut out,
                );
            }
            Out::Args { delta, .. } => {
                if let Some(Item::Call { id, arguments, .. }) = &mut self.open {
                    arguments.push_str(delta);
                    let id = id.clone();
                    out.push(self.event(
                        "response.function_call_arguments.delta",
                        json!({"item_id": id, "output_index": index, "delta": delta}),
                    ));
                }
            }
        }
        out
    }

    /// The last events: the open item closed, then `response.completed` (or `response.incomplete` for a reply its limit
    /// cut) with the whole response.
    pub fn end(&mut self, finish: &Finish, usage: &Usage) -> Vec<String> {
        let mut out = Vec::new();
        self.begin(&mut out);
        self.close(&mut out);
        let (status, incomplete) = responses_status(finish);
        let response = self.response(status, incomplete, Some(usage));
        let kind = if status == "completed" {
            "response.completed"
        } else {
            "response.incomplete"
        };
        out.push(self.event(kind, json!({"response": response})));
        out
    }

    /// The last events of a stream that failed after it started, as OpenAI's: `error` (the error's `code`, `message`
    /// and `param`), then `response.failed` with the items done and the error.
    pub fn fail(&mut self, error: &ApiError) -> Vec<String> {
        let mut out = Vec::new();
        self.begin(&mut out);
        let (code, message) = (&error.code, &error.message);
        out.push(self.event("error", json!({"code": code, "message": message, "param": error.param})));
        let mut response = self.response("failed", None, None);
        response["error"] = json!({"code": code, "message": message});
        out.push(self.event("response.failed", json!({"response": response})));
        out
    }

    /// The whole response, its pieces given: as [`ResponseEvents::end`]'s, its events not sent.
    pub fn whole(mut self, pieces: &[Out], finish: &Finish, usage: &Usage) -> Json {
        for piece in pieces {
            let _ = self.piece(piece);
        }
        self.close(&mut Vec::new());
        let (status, incomplete) = responses_status(finish);
        self.response(status, incomplete, Some(usage))
    }
}

/// A Responses status of a finish: `completed`, or `incomplete` with its reason.
fn responses_status(finish: &Finish) -> (&'static str, Option<&'static str>) {
    match finish {
        Finish::Length => ("incomplete", Some("max_output_tokens")),
        Finish::ContentFilter => ("incomplete", Some("content_filter")),
        _ => ("completed", None),
    }
}

#[cfg(test)]
#[path = "answer_tests.rs"]
mod tests;
