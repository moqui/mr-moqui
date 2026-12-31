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
//!   `tool_call_id` and `name`; the images of a user's message or a tool's result as parts of its content, each naming
//!   one of the body's `images`, `data:` URLs read back into bytes before the engine has them), Chat Completions' tool list, and the options: `max_tokens` (the request's output
//!   limit, else the model's), the request's reasoning level's options (the model's `<reasoning level=...>`, such as
//!   Qwen4's `reasoning_effort`), `enable_thinking` (a reasoning level of medium or more, unless the level's options or
//!   the model's `api-config` say, by `enable_thinking` or a `reasoning_effort` other than `off`), `schema` (a response schema, held by the script's grammar) and `cache` (the user and the
//!   conversation, so a conversation's next turn reuses its key/value cache and goes to the session that has it), and
//!   `cache_prefix` with it (the user: whose conversations may share the system text and tools they start with, never
//!   another user's). Glimmer and NemoChonk also replay reasoning before the commentary and tool calls,
//!   subject to the same endpoint, model and turn policy as Chat Completions.
//! - **The stream** ([`open_stream`]): the engine's [`LocalEngine::chat`] runs on a thread of its own within the
//!   process-wide permits ([`super::with_permit`]), its text read by [`ScriptText`] (moqui-ml-api's `script`, which
//!   the helper's serve mode shares; plans/archive/Candle-Vulkan.md §6) into the facade's own events, written
//!   as the fake protocol's event stream (`started`, `text`, `reasoning`, `tool`, `args`, `tool_end`, `usage`,
//!   `finish`), or a `local_error` event naming the [`LocalError`]'s code. The call's deadline and its abort (a cancel,
//!   or the caller no longer reading) end the engine's call.
//! - **Tool calls** (moqui-ml-api's `ToolText`), per template family (the engine's [`LocalEngine::tool_format`], the script's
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
use crate::provider::{CancelToken, ModelRequest, ReplayItem, Role};
use crate::registry::Target;
use moqui_core::outbound::OpenResponse;
use moqui_lib::sync::Abort;
use moqui_ml_api::script::{CallIds, Generated, ScriptText};
use moqui_ml_api::tool_text::Piece;

/// The chat body the `local` protocol sends itself: the messages, the tools and the options a chat script takes.
pub fn encode(request: &ModelRequest, target: &Target) -> Json {
    let replay = moqui_ml_api::chat::replays_reasoning(&target.model.name);
    let replays = replay.then(|| request.replays(target));
    let mut messages = Vec::new();
    let mut images: Vec<String> = Vec::new();
    let system = request.system_text();
    if !system.is_empty() {
        messages.push(json!({"role": "system", "content": system}));
    }
    for (index, message) in request.history.iter().enumerate() {
        let text = request.text_of(index);
        let item = match message.role {
            Role::User if message.note && crate::provider::join_note(&mut messages, &text) => continue,
            Role::User => json!({"role": "user", "content": content_of(request, index, &text, &mut images)}),
            Role::Assistant => {
                // A recovered call originally written as text needs a structured assistant call to
                // match the following tool result. Leave JSON tool mode's raw replay alone.
                let structured = !message.tool_calls.is_empty()
                    && (message.raw.is_none()
                        || (replay && target.model.behavior.tool_mode == crate::conf::ToolMode::Native));
                let content = if structured {
                    &text
                } else {
                    message.raw.as_deref().unwrap_or(&text)
                };
                let mut item = json!({"role": "assistant", "content": content});
                // only a reply sent back as the model wrote it holds marks of its own (`ml/lib/chat_text.js`)
                if structured || message.raw.is_none() {
                    item["neutral_assistant"] = json!(true);
                }
                if let Some(bag) = replays.as_ref().and_then(|bags| bags[index]) {
                    for entry in &bag.items {
                        if let ReplayItem::ReasoningContent { text } = entry {
                            item["reasoning_content"] = json!(text);
                        }
                    }
                }
                if structured {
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
                "content": content_of(request, index, &text, &mut images),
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
    if replay && said("temperature").is_none() {
        if let Some(temperature) = target.model.behavior.temperature {
            options.insert("temperature".to_string(), json!(temperature));
        }
    }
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
        // the user's conversations with the same system text and tools may share having run them (`ml/qwen4.js`)
        options.insert("cache_prefix".to_string(), json!(user));
    }
    let mut body = json!({
        "model": target.model.name,
        "messages": messages,
        "options": options,
        "caller": user,
        "stream": true,
    });
    if !images.is_empty() {
        body["images"] = json!(images);
    }
    body
}

/// After the sounds of a message.
const HEARD: &str = "Say what is heard in the sounds above, not what the pictures suggest.";

/// Message `index`'s content: its text, or with images shown or sounds a list of them and then the text, which names them.
fn content_of(request: &ModelRequest, index: usize, text: &str, images: &mut Vec<String>) -> Json {
    let mut parts: Vec<Json> = Vec::new();
    // The files of a request are one list, whatever each is. A film's sounds and pictures are in the order of time, each sound right
    // under its own line, and `HEARD` after them: any other way MiniCPM-o often says that nobody speaks, or names the sounds that
    // go with the pictures (plans/ML-Helper-Initial.md has the counts).
    let mut sounds = request.sounds_of(index).peekable();
    let mut hear = |parts: &mut Vec<Json>, images: &mut Vec<String>, shown: usize| {
        while let Some(sound) = sounds.next_if(|sound| sound.after <= shown) {
            parts.push(json!({"type": "text", "text": sound.line}));
            parts.push(json!({"type": "audio", "audio": images.len()}));
            images.push(sound.url.to_string());
        }
    };
    for (shown, (_, picture)) in request.pictures_of(index).into_iter().enumerate() {
        hear(&mut parts, images, shown);
        parts.push(json!({"type": "image", "image": images.len()}));
        images.push(picture.data_url());
    }
    hear(&mut parts, images, usize::MAX);
    if request.sounds_of(index).next().is_some() {
        parts.push(json!({"type": "text", "text": HEARD}));
    }
    if parts.is_empty() {
        return json!(text);
    }
    parts.push(json!({"type": "text", "text": text}));
    Json::Array(parts)
}

/// The body's images as their files.
fn images_of(body: &Json) -> Result<Vec<Vec<u8>>, String> {
    use base64::Engine as _;
    let given = body.get("images").and_then(Json::as_array).into_iter().flatten();
    given
        .enumerate()
        .map(|(index, url)| {
            url.as_str()
                .and_then(|url| url.split_once(";base64,"))
                .and_then(|(_, data)| base64::engine::general_purpose::STANDARD.decode(data).ok())
                .ok_or_else(|| format!("image {} of the request is not a data: URL", index + 1))
        })
        .collect()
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
    let images = match images_of(body) {
        Ok(images) => images,
        Err(why) => {
            let refused = event(&json!({"type": "local_error", "code": "invalid", "message": why}));
            return response(Box::new(std::io::Cursor::new(refused)));
        }
    };
    let request = ChatRequest {
        images,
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
fn piece_events(pieces: Vec<Piece>, ids: &mut CallIds, replay: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    for piece in pieces {
        match piece {
            Piece::Text(text) => bytes.extend(event(&json!({"type": "text", "delta": text}))),
            Piece::Reasoning(text) => {
                bytes.extend(event(&json!({"type": "reasoning", "delta": text, "replay": replay})))
            }
            Piece::Call { name, arguments } => {
                let (index, id) = ids.next_call();
                bytes.extend(event(&json!({"type": "tool", "index": index, "id": id, "name": name})));
                bytes.extend(event(&json!({"type": "args", "index": index, "delta": arguments})));
                bytes.extend(event(&json!({"type": "tool_end", "index": index})));
            }
        }
    }
    bytes
}

/// How often the reader is told that the engine is at work. A long prompt gives no token for minutes, and the reader
/// takes a silence of its endpoint's `idle-timeout` for a lost call; the call's own deadline is what ends it.
const KEEP_ALIVE: Duration = Duration::from_secs(15);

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
    let mut parser: Option<ScriptText> = None;
    let mut replay = false;
    let mut ids = CallIds::new();
    if sender
        .send(event(
            &json!({"type": "started", "model": model.name, "id": format!("local-{}", ids.prefix())}),
        ))
        .is_err()
    {
        return;
    }
    let done = std::sync::atomic::AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        // the caller's abort (a cancel, or no longer reading) cancels the engine's call
        scope.spawn(|| {
            let mut told = Instant::now();
            while !done.load(std::sync::atomic::Ordering::SeqCst) {
                if abort.is_aborted() {
                    cancel.cancel();
                    return;
                }
                if told.elapsed() >= KEEP_ALIVE {
                    told = Instant::now();
                    // a full channel has events the reader has yet to take
                    let _ = sender.try_send(b": working\n\n".to_vec());
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        });
        let result = super::with_permit(&call, || {
            // the model's info, asked once per spec within the permit (and the endpoint's slot, which the caller holds), so
            // cold calls load the model inside the engine's bounds: the family's tool format, known before the reply
            // streams (no tools: none needed), and its context, for the next call's limit and the gateway's `/models`
            let format = engine.tool_format(model, request, &call);
            replay = matches!(format.as_deref(), Some("atem" | "mistral"));
            let parser = parser.insert(ScriptText::new(format.as_deref(), &request.options));
            engine.chat(
                model,
                request,
                &mut |text| {
                    let mut pieces = Vec::new();
                    parser.push(text, &mut pieces);
                    if pieces.is_empty() {
                        return !abort.is_aborted();
                    }
                    sender.send(piece_events(pieces, &mut ids, replay)).is_ok() && !abort.is_aborted()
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
            if let Some(parser) = parser.as_mut() {
                parser.finish(&mut pieces);
            }
            bytes.extend(piece_events(pieces, &mut ids, replay));
            bytes.extend(event(
                &json!({"type": "usage", "input": reply.input, "cached_input": reply.cached,
                "cache_write": 0, "output": reply.output, "reasoning": reply.reasoning, "estimated": reply.estimated}),
            ));
            let finish = match parser.as_ref() {
                Some(parser) => parser.finish_reason(&reply.finish),
                None => reply.finish.as_str(),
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

/// A chat reply of the script's `generate` result: its text, finish and usage (moqui-ml-api's [`Generated`]).
pub fn reply_of(result: &Json) -> ChatReply {
    let generated = Generated::of(result);
    ChatReply {
        text: generated.text,
        finish: generated.finish,
        input: generated.input,
        cached: generated.cached,
        output: generated.output,
        reasoning: generated.reasoning,
        estimated: false,
        first_token_ms: generated.first_token_ms,
    }
}

#[cfg(test)]
#[path = "chat_tests.rs"]
mod tests;
