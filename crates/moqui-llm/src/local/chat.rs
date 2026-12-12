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

//! Chat on the built-in engine (plans/archive/Machine-Learning.md §2.11, D41): the `local` protocol's half of the
//! `chat` mode.
//!
//! - **The request** ([`encode`]): the facade's [`ModelRequest`] as a chat model script takes it, Hugging Face's chat
//!   messages (the system text first; an assistant's `tool_calls` with object `arguments`; a tool result's
//!   `tool_call_id` and `name`), Chat Completions' tool list, and the options: `max_tokens` (the request's output
//!   limit, else the model's), the request's reasoning level's options (the model's `<reasoning level=...>`, such as
//!   Qwen4's `reasoning_effort`), `enable_thinking` (a reasoning level of medium or more, unless the level's options or
//!   the model's `api-config` say, by `enable_thinking` or a `reasoning_effort` other than `off`), `schema` (a response schema, held by the script's grammar) and `cache` (the user and the
//!   conversation, so a conversation's next turn reuses its key/value cache and goes to the session that has it).
//! - **The stream** ([`open_stream`]): the engine's [`LocalEngine::chat`] runs on a thread of its own within the
//!   process-wide permits ([`super::with_permit`]), its text read by [`ToolText`] into the facade's own events, written
//!   as the fake protocol's event stream (`started`, `text`, `reasoning`, `tool`, `args`, `tool_end`, `usage`,
//!   `finish`), or a `local_error` event naming the [`LocalError`]'s code. The call's deadline and its abort (a cancel,
//!   or the caller no longer reading) end the engine's call.
//! - **Tool calls** ([`ToolText`]), per template family (the engine's [`LocalEngine::tool_format`], the script's
//!   `info`), as the endpoint protocols decode theirs, and only when tools were offered: Hermes' and Qwen's
//!   `<tool_call>{"name": ..., "arguments": ...}</tool_call>`, or Qwen's XML inside the same tags
//!   (`<function=name><parameter=p>value</parameter></function>`, Qwen3-Coder's and Qwen4's), anywhere in the reply (an unclosed one at the end read
//!   too), and for Llama 3's format alone its JSON reply (`<|python_tag|>`, or a reply that is a JSON object with a
//!   `name` that is an offered tool's and `parameters` or `arguments`, several separated by `;`). A reply of JSON that
//!   is not such a call is text. A Qwen3 `<think>…</think>` is reasoning. A call's arguments given as a JSON string are
//!   read as the object it holds.
//! - **Usage**: the script's prompt, cached, reply and reasoning tokens; when the caller stopped the reply and the
//!   script did not answer, the engine's count of what streamed, sent as estimated (`LlmCall.usageEstimated`).

use std::io::Read;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value as Json};

use super::{Call, ChatReply, ChatRequest, LocalEngine, LocalError};
use crate::conf::{ModelConf, ReasoningLevel};
use crate::provider::{CancelToken, ModelRequest, Role};
use crate::registry::Target;
use moqui_core::outbound::OpenResponse;
use moqui_lib::sync::Abort;

/// The chat body the `local` protocol sends itself: the messages, the tools and the options a chat script takes.
pub fn encode(request: &ModelRequest, target: &Target) -> Json {
    let mut messages = Vec::new();
    let system = request.system_text();
    if !system.is_empty() {
        messages.push(json!({"role": "system", "content": system}));
    }
    for (index, message) in request.history.iter().enumerate() {
        let text = request.text_of(index);
        let item = match message.role {
            Role::User => json!({"role": "user", "content": text}),
            Role::Assistant => {
                let content = message.raw.as_deref().unwrap_or(&text);
                let mut item = json!({"role": "assistant", "content": content});
                if !message.tool_calls.is_empty() && message.raw.is_none() {
                    item["tool_calls"] = Json::Array(
                        message
                            .tool_calls
                            .iter()
                            .map(|call| {
                                json!({"id": call.id, "type": "function",
                                    "function": {"name": call.name, "arguments": call.arguments}})
                            })
                            .collect(),
                    );
                }
                item
            }
            Role::Tool => json!({
                "role": "tool",
                "content": text,
                "tool_call_id": message.tool_call_id,
                "name": message.tool_name,
            }),
        };
        messages.push(item);
    }
    let tools: Vec<Json> = request
        .sorted_tools()
        .iter()
        .map(|tool| {
            json!({"type": "function", "function": {
                "name": tool.name, "description": tool.description, "parameters": tool.schema()}})
        })
        .collect();
    let level = request.level(target);
    // the level's own options (the model's `<reasoning level=...>`, Qwen4's `reasoning_effort`), over its api-config
    let patch = target.model.reasoning.get(&level).and_then(Json::as_object);
    let said = |name: &str| {
        patch
            .and_then(|patch| patch.get(name))
            .or_else(|| target.model.api_config.as_ref().and_then(|config| config.get(name)))
    };
    let configured_thinking = said("enable_thinking").and_then(Json::as_bool).or_else(|| {
        said("reasoning_effort")
            .and_then(Json::as_str)
            .map(|effort| effort != "off" && effort != "none")
    });
    let thinking = configured_thinking.unwrap_or(matches!(
        level,
        ReasoningLevel::Medium | ReasoningLevel::High | ReasoningLevel::Max
    ));
    let user = moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|user| !user.is_empty())
        .unwrap_or_else(|| "system".to_string());
    let mut options = Map::new();
    if let Some(max) = request.max_output(target) {
        options.insert("max_tokens".to_string(), json!(max));
    }
    if let Some(patch) = patch {
        for (name, value) in patch {
            options.insert(name.clone(), value.clone());
        }
    }
    options.insert("enable_thinking".to_string(), json!(thinking));
    if !tools.is_empty() {
        options.insert("tools".to_string(), Json::Array(tools));
    }
    if let Some(schema) = &request.response_schema {
        options.insert("schema".to_string(), schema.schema.clone());
    }
    if let Some(key) = &request.cache_key {
        options.insert("cache".to_string(), json!(format!("{user}\n{key}")));
    }
    json!({
        "model": target.model.name,
        "messages": messages,
        "options": options,
        "caller": user,
        "stream": true,
    })
}

/// A piece of a reply as the facade sees it.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    Reasoning(String),
    /// A tool call: its name and its arguments as JSON text (an object).
    Call {
        name: String,
        arguments: String,
    },
}

const TOOL_OPEN: &str = "<tool_call>";
const TOOL_CLOSE: &str = "</tool_call>";
const THINK_OPEN: &str = "<think>";
const THINK_CLOSE: &str = "</think>";
/// A call written as Qwen's XML, inside the tool call tags.
const FUNCTION_OPEN: &str = "<function=";
const FUNCTION_CLOSE: &str = "</function>";
const PARAMETER_OPEN: &str = "<parameter=";
const PARAMETER_CLOSE: &str = "</parameter>";
const PYTHON_TAG: &str = "<|python_tag|>";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Before anything but whitespace (a Llama 3 JSON reply is told here).
    Start,
    Text,
    Think,
    Call,
    /// A Llama 3 JSON reply, read whole at the end.
    Json,
}

/// How a template family writes tool calls (a chat script's `info(model).tool_format`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolFormat {
    /// `<tool_call>` tags (Hermes, Qwen); also taken for a family the engine could not tell.
    Hermes,
    /// Llama 3's JSON reply.
    Llama3,
}

impl ToolFormat {
    /// The format a script names (`llama3`), Hermes' otherwise.
    pub fn of(name: Option<&str>) -> ToolFormat {
        match name {
            Some("llama3") => ToolFormat::Llama3,
            _ => ToolFormat::Hermes,
        }
    }
}

/// Reads a chat model's text into text, reasoning and tool calls as it streams, holding back what could be the start
/// of a tag.
#[derive(Debug)]
pub struct ToolText {
    format: ToolFormat,
    /// The offered tools' names (none: no call is read).
    tools: Vec<String>,
    state: State,
    buffer: String,
    /// Whitespace held until text follows (dropped before a call and at the end).
    pending_ws: String,
    /// Drop the whitespace that starts the next text (after `</think>`).
    trim_next: bool,
    /// Whether the reasoning in progress has had more than whitespace (its leading whitespace is dropped).
    thought: bool,
    calls: usize,
    /// Each offered tool's parameters whose schema type is `string`, for a call written as XML (Qwen's
    /// `<function=…><parameter=…>`), whose values are text.
    string_params: std::collections::HashMap<String, std::collections::HashSet<String>>,
}

impl ToolText {
    /// `tools`: the names of the tools offered; calls are read only when there are some, and a Llama 3 JSON reply only
    /// of `format` [`ToolFormat::Llama3`] and naming one of them.
    pub fn new(format: ToolFormat, tools: Vec<String>) -> Self {
        Self {
            format,
            tools,
            state: State::Start,
            buffer: String::new(),
            pending_ws: String::new(),
            trim_next: true,
            thought: false,
            calls: 0,
            string_params: std::collections::HashMap::new(),
        }
    }

    /// The offered tools as Chat Completions lists them (`[{type, function: {name, parameters}}]`): their string
    /// parameters, for calls written as XML.
    pub fn with_schemas(mut self, tools: Option<&Json>) -> Self {
        for tool in tools.and_then(Json::as_array).into_iter().flatten() {
            let function = tool.get("function").unwrap_or(tool);
            let Some(name) = function.get("name").and_then(Json::as_str) else {
                continue;
            };
            let strings = function
                .pointer("/parameters/properties")
                .and_then(Json::as_object)
                .map(|properties| {
                    properties
                        .iter()
                        .filter(|(_, schema)| schema.get("type").and_then(Json::as_str) == Some("string"))
                        .map(|(param, _)| param.clone())
                        .collect()
                })
                .unwrap_or_default();
            self.string_params.insert(name.to_string(), strings);
        }
        self
    }

    /// The calls read so far.
    pub fn calls(&self) -> usize {
        self.calls
    }

    /// More of the model's text.
    pub fn push(&mut self, text: &str, out: &mut Vec<Piece>) {
        self.buffer.push_str(text);
        self.scan(false, out);
    }

    /// The end of the text: what is held is given out (an unclosed call read as far as it goes).
    pub fn finish(&mut self, out: &mut Vec<Piece>) {
        self.scan(true, out);
        match self.state {
            State::Call => {
                let body = std::mem::take(&mut self.buffer);
                if !self.call(&body, out) {
                    self.text(&format!("{TOOL_OPEN}{body}"), out);
                }
            }
            State::Json => {
                let body = std::mem::take(&mut self.buffer);
                if !self.json_calls(&body, out) {
                    self.text(&body, out);
                }
            }
            State::Think => {
                let body = std::mem::take(&mut self.buffer);
                self.reasoning(&body, out);
            }
            State::Start | State::Text => {
                let rest = std::mem::take(&mut self.buffer);
                self.text(&rest, out);
            }
        }
        self.pending_ws.clear();
    }

    fn text(&mut self, text: &str, out: &mut Vec<Piece>) {
        let text = if self.trim_next {
            let trimmed = text.trim_start();
            if !trimmed.is_empty() {
                self.trim_next = false;
            }
            trimmed
        } else {
            text
        };
        if text.is_empty() {
            return;
        }
        if text.trim().is_empty() {
            self.pending_ws.push_str(text);
            return;
        }
        let held = std::mem::take(&mut self.pending_ws);
        let joined = format!("{held}{text}");
        // keep trailing whitespace back too: a call may follow it
        let kept = joined.trim_end();
        let tail = &joined[kept.len()..];
        out.push(Piece::Text(kept.to_string()));
        self.pending_ws.push_str(tail);
    }

    /// Reasoning, its leading whitespace dropped.
    fn reasoning(&mut self, text: &str, out: &mut Vec<Piece>) {
        let text = if self.thought { text } else { text.trim_start() };
        if !text.is_empty() {
            self.thought = true;
            out.push(Piece::Reasoning(text.to_string()));
        }
    }

    fn scan(&mut self, end: bool, out: &mut Vec<Piece>) {
        loop {
            match self.state {
                State::Start => {
                    let trimmed = self.buffer.trim_start();
                    if trimmed.is_empty() {
                        return;
                    }
                    let json_calls = self.format == ToolFormat::Llama3 && !self.tools.is_empty();
                    if json_calls && trimmed.starts_with(PYTHON_TAG) {
                        // a python tag starts a call: what follows is never text
                        self.buffer = trimmed.strip_prefix(PYTHON_TAG).unwrap_or(trimmed).to_string();
                        self.state = State::Json;
                        return;
                    }
                    if json_calls && trimmed.starts_with('{') {
                        let body = trimmed.to_string();
                        self.buffer = body;
                        self.state = State::Json;
                        return;
                    }
                    if !end && json_calls && PYTHON_TAG.starts_with(trimmed) {
                        return;
                    }
                    self.state = State::Text;
                }
                State::Text => {
                    let calls = self.format == ToolFormat::Hermes && !self.tools.is_empty();
                    let tags: &[&str] = if calls { &[TOOL_OPEN, THINK_OPEN] } else { &[THINK_OPEN] };
                    let found = [(TOOL_OPEN, State::Call), (THINK_OPEN, State::Think)]
                        .into_iter()
                        .filter(|(tag, _)| tags.contains(tag))
                        .filter_map(|(tag, next)| self.buffer.find(tag).map(|at| (at, tag, next)))
                        .min_by_key(|(at, _, _)| *at);
                    if let Some((at, tag, next)) = found {
                        let before = self.buffer[..at].to_string();
                        self.buffer.drain(..at + tag.len());
                        self.text(&before, out);
                        if next == State::Call {
                            self.pending_ws.clear();
                        }
                        self.thought = false;
                        self.state = next;
                        continue;
                    }
                    let keep = if end { 0 } else { partial_tag(&self.buffer, tags) };
                    let emit = self.buffer.len() - keep;
                    if emit > 0 {
                        let piece: String = self.buffer.drain(..emit).collect();
                        self.text(&piece, out);
                    }
                    return;
                }
                State::Think => {
                    if let Some(at) = self.buffer.find(THINK_CLOSE) {
                        let thought: String = self.buffer[..at].to_string();
                        self.buffer.drain(..at + THINK_CLOSE.len());
                        self.reasoning(&thought, out);
                        self.trim_next = true;
                        self.state = State::Text;
                        continue;
                    }
                    let keep = if end {
                        0
                    } else {
                        partial_tag(&self.buffer, &[THINK_CLOSE])
                    };
                    let emit = self.buffer.len() - keep;
                    if emit > 0 {
                        let piece: String = self.buffer.drain(..emit).collect();
                        self.reasoning(&piece, out);
                    }
                    return;
                }
                State::Call => {
                    let Some(at) = self.buffer.find(TOOL_CLOSE) else { return };
                    let body: String = self.buffer[..at].to_string();
                    self.buffer.drain(..at + TOOL_CLOSE.len());
                    if self.call(&body, out) {
                        self.trim_next = true;
                    } else {
                        self.text(&format!("{TOOL_OPEN}{body}{TOOL_CLOSE}"), out);
                    }
                    self.state = State::Text;
                }
                State::Json => return,
            }
        }
    }

    /// A call's body: JSON, `{"name": ..., "arguments" | "parameters": ...}`, or Qwen's XML ([`Self::xml_call`]);
    /// false when it is neither.
    fn call(&mut self, body: &str, out: &mut Vec<Piece>) -> bool {
        let piece = if body.trim_start().starts_with(FUNCTION_OPEN) {
            self.xml_call(body)
        } else {
            let mut values = serde_json::Deserializer::from_str(body.trim()).into_iter::<Json>();
            let Some(Ok(value)) = values.next() else { return false };
            call_of(&value)
        };
        match piece {
            Some(piece) => {
                self.calls += 1;
                self.pending_ws.clear();
                out.push(piece);
                true
            }
            None => false,
        }
    }

    /// A call written as Qwen's chat templates (Qwen3-Coder's, Qwen4's) write it:
    /// `<function=NAME>` then `<parameter=PARAM>\nVALUE\n</parameter>` for each argument, then `</function>` (an
    /// unclosed one read as far as it goes). A value loses one newline at each end; a string parameter's (the tool's
    /// schema says) is text, another's is read as JSON where it parses, else text.
    fn xml_call(&self, body: &str) -> Option<Piece> {
        let rest = body.trim_start().strip_prefix(FUNCTION_OPEN)?;
        let end = rest.find('>')?;
        let name = rest[..end].trim().to_string();
        if name.is_empty() {
            return None;
        }
        let strings = self.string_params.get(&name);
        let mut args = Map::new();
        let mut rest = &rest[end + 1..];
        while let Some(at) = rest.find(PARAMETER_OPEN) {
            let after = &rest[at + PARAMETER_OPEN.len()..];
            let close = after.find('>')?;
            let param = after[..close].trim().to_string();
            let value_and_more = &after[close + 1..];
            let (value, next) = match value_and_more.find(PARAMETER_CLOSE) {
                Some(stop) => (&value_and_more[..stop], &value_and_more[stop + PARAMETER_CLOSE.len()..]),
                None => {
                    let stop = value_and_more.find(FUNCTION_CLOSE).unwrap_or(value_and_more.len());
                    (&value_and_more[..stop], "")
                }
            };
            let value = value.strip_prefix('\n').unwrap_or(value);
            let value = value.strip_suffix('\n').unwrap_or(value);
            let is_string = strings.is_some_and(|strings| strings.contains(&param));
            let parsed = if is_string {
                Json::String(value.to_string())
            } else {
                serde_json::from_str::<Json>(value.trim()).unwrap_or_else(|_| Json::String(value.to_string()))
            };
            args.insert(param, parsed);
            rest = next;
        }
        Some(Piece::Call {
            name,
            arguments: Json::Object(args).to_string(),
        })
    }

    /// A Llama 3 reply of one or more calls of offered tools (separated by `;` or whitespace); false when it is not
    /// that (a JSON answer, a name no tool has).
    fn json_calls(&mut self, body: &str, out: &mut Vec<Piece>) -> bool {
        let mut pieces = Vec::new();
        let mut rest = body.trim();
        while !rest.is_empty() {
            let mut values = serde_json::Deserializer::from_str(rest).into_iter::<Json>();
            let Some(Ok(value)) = values.next() else { return false };
            let used = values.byte_offset();
            let Some(piece) = call_of(&value) else { return false };
            if !matches!(&piece, Piece::Call { name, .. } if self.tools.contains(name)) {
                return false;
            }
            pieces.push(piece);
            rest = rest[used..].trim_start().trim_start_matches(';').trim_start();
        }
        if pieces.is_empty() {
            return false;
        }
        self.calls += pieces.len();
        out.extend(pieces);
        true
    }
}

/// A call of a parsed body: a `name` and an object of `arguments` or `parameters` (a JSON string of one read).
fn call_of(value: &Json) -> Option<Piece> {
    let name = value.get("name")?.as_str()?.to_string();
    let args = value
        .get("arguments")
        .or_else(|| value.get("parameters"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let args = match args {
        Json::String(text) => serde_json::from_str::<Json>(&text).ok().filter(Json::is_object)?,
        Json::Object(map) => Json::Object(map),
        Json::Null => json!({}),
        _ => return None,
    };
    Some(Piece::Call {
        name,
        arguments: args.to_string(),
    })
}

/// How many bytes at the end of `text` could start one of `tags` (to be held back), on a char boundary.
fn partial_tag(text: &str, tags: &[&str]) -> usize {
    let mut keep = 0;
    for tag in tags {
        for n in (1..tag.len()).rev() {
            if n <= text.len() && text.is_char_boundary(text.len() - n) && tag.starts_with(&text[text.len() - n..]) {
                keep = keep.max(n);
                break;
            }
        }
    }
    keep
}

/// The engine's chat as the fake protocol's event stream, read as the call's response body.
pub fn open_stream(
    engine: &'static dyn LocalEngine,
    body: &Json,
    model: &ModelConf,
    timeout: Duration,
    abort: &Abort,
) -> OpenResponse {
    let (sender, receiver) = mpsc::sync_channel::<Vec<u8>>(64);
    let request = ChatRequest {
        messages: body.get("messages").cloned().unwrap_or_else(|| json!([])),
        options: body.get("options").cloned().unwrap_or_else(|| json!({})),
        affinity: body
            .pointer("/options/cache")
            .and_then(Json::as_str)
            .map(str::to_string),
        caller: body.get("caller").and_then(Json::as_str).map(str::to_string),
    };
    let model = model.clone();
    let abort = abort.clone();
    let started =
        std::thread::Builder::new()
            .name("llm-local-chat".to_string())
            .spawn(moqui_core::context::framework_thread(move || {
                run(engine, &request, &model, timeout, &abort, &sender);
            }));
    if let Err(error) = started {
        let body = event(&json!({"type": "local_error", "code": "failed",
            "message": format!("the built-in engine's chat thread did not start: {error}")}));
        return response(Box::new(std::io::Cursor::new(body)));
    }
    response(Box::new(Stream {
        receiver,
        current: std::io::Cursor::new(Vec::new()),
    }))
}

fn response(reader: Box<dyn Read + Send>) -> OpenResponse {
    OpenResponse {
        status: 200,
        headers: vec![("content-type".to_string(), "text/event-stream".to_string())],
        length: None,
        reader,
    }
}

fn event(value: &Json) -> Vec<u8> {
    format!("data: {value}\n\n").into_bytes()
}

/// The pieces as the fake protocol's events.
fn piece_events(pieces: Vec<Piece>, next_call: &mut u32, call_ids: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for piece in pieces {
        match piece {
            Piece::Text(text) => bytes.extend(event(&json!({"type": "text", "delta": text}))),
            Piece::Reasoning(text) => bytes.extend(event(&json!({"type": "reasoning", "delta": text}))),
            Piece::Call { name, arguments } => {
                let index = *next_call;
                *next_call += 1;
                let id = format!("call_{call_ids}_{index}");
                bytes.extend(event(&json!({"type": "tool", "index": index, "id": id, "name": name})));
                bytes.extend(event(&json!({"type": "args", "index": index, "delta": arguments})));
                bytes.extend(event(&json!({"type": "tool_end", "index": index})));
            }
        }
    }
    bytes
}

/// Runs the engine's chat, sending its events until it ends or the reader goes.
fn run(
    engine: &'static dyn LocalEngine,
    request: &ChatRequest,
    model: &ModelConf,
    timeout: Duration,
    abort: &Abort,
    sender: &mpsc::SyncSender<Vec<u8>>,
) {
    let cancel = CancelToken::new();
    let call = Call::new(Some(Instant::now() + timeout), Some(&cancel));
    let tools: Vec<String> = request
        .options
        .get("tools")
        .and_then(Json::as_array)
        .map(|tools| {
            tools
                .iter()
                .filter_map(|tool| tool.get("function").unwrap_or(tool).get("name")?.as_str())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let mut parser: Option<ToolText> = None;
    let mut next_call = 0u32;
    let call_ids = format!(
        "{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() & 0xffff_ffff_ffff)
    );
    if sender
        .send(event(
            &json!({"type": "started", "model": model.name, "id": format!("local-{call_ids}")}),
        ))
        .is_err()
    {
        return;
    }
    let done = std::sync::atomic::AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        // the caller's abort (a cancel, or no longer reading) cancels the engine's call
        scope.spawn(|| {
            while !done.load(std::sync::atomic::Ordering::SeqCst) {
                if abort.is_aborted() {
                    cancel.cancel();
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        });
        let result = super::with_permit(&call, || {
            // the model's info, asked once per spec within the permit (and the endpoint's slot, which the caller holds), so
            // cold calls load the model inside the engine's bounds: the family's tool format, known before the reply
            // streams (no tools: none needed), and its context, for the next call's limit and the gateway's `/models`
            let format = engine.tool_format(model, request, &call);
            let format = if tools.is_empty() {
                ToolFormat::Hermes
            } else {
                ToolFormat::of(format.as_deref())
            };
            let parser = parser.insert(ToolText::new(format, tools.clone()).with_schemas(request.options.get("tools")));
            engine.chat(
                model,
                request,
                &mut |text| {
                    let mut pieces = Vec::new();
                    parser.push(text, &mut pieces);
                    if pieces.is_empty() {
                        return !abort.is_aborted();
                    }
                    sender.send(piece_events(pieces, &mut next_call, &call_ids)).is_ok() && !abort.is_aborted()
                },
                &call,
            )
        });
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        result
    });
    let mut bytes = Vec::new();
    match result {
        Ok(reply) => {
            let mut pieces = Vec::new();
            let calls = match parser.as_mut() {
                Some(parser) => {
                    parser.finish(&mut pieces);
                    parser.calls()
                }
                None => 0,
            };
            bytes.extend(piece_events(pieces, &mut next_call, &call_ids));
            bytes.extend(event(
                &json!({"type": "usage", "input": reply.input, "cached_input": reply.cached,
                "cache_write": 0, "output": reply.output, "reasoning": reply.reasoning, "estimated": reply.estimated}),
            ));
            let finish = if calls > 0 && reply.finish == "stop" {
                "tool_calls"
            } else {
                reply.finish.as_str()
            };
            bytes.extend(event(&json!({"type": "finish", "reason": finish})));
        }
        Err(error) => {
            bytes.extend(event(
                &json!({"type": "local_error", "code": error.code(), "message": error.message()}),
            ));
        }
    }
    let _ = sender.send(bytes);
}

/// The events the engine's thread sends, as a body to read.
struct Stream {
    receiver: mpsc::Receiver<Vec<u8>>,
    current: std::io::Cursor<Vec<u8>>,
}

impl Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let read = self.current.read(buffer)?;
            if read > 0 {
                return Ok(read);
            }
            match self.receiver.recv() {
                Ok(bytes) => self.current = std::io::Cursor::new(bytes),
                // the engine's thread is done
                Err(_) => return Ok(0),
            }
        }
    }
}

/// The [`LocalError`] of a code [`LocalError::code`] gives.
pub fn error_of(code: &str, message: &str) -> LocalError {
    let message = message.to_string();
    match code {
        "notBuiltIn" => LocalError::NotBuiltIn(message),
        "notDownloaded" => LocalError::NotDownloaded(message),
        "invalid" => LocalError::Invalid(message),
        "timeout" => LocalError::Timeout(message),
        "canceled" => LocalError::Canceled(message),
        _ => LocalError::Failed(message),
    }
}

/// A chat reply of the script's `generate` result: its text, finish and usage.
pub fn reply_of(result: &Json) -> ChatReply {
    let count = |path: &str| result.pointer(path).and_then(Json::as_u64).unwrap_or(0);
    ChatReply {
        text: result
            .get("text")
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_string(),
        finish: result
            .get("finish")
            .and_then(Json::as_str)
            .unwrap_or("stop")
            .to_string(),
        input: count("/usage/input"),
        cached: count("/usage/cached"),
        output: count("/usage/output"),
        reasoning: count("/usage/reasoning"),
        estimated: false,
        first_token_ms: result.pointer("/timings/first_token_ms").and_then(Json::as_u64),
    }
}

#[cfg(test)]
#[path = "chat_tests.rs"]
mod tests;
