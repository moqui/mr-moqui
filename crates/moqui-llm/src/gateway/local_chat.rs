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
//! - **The request** ([`read_chat`], [`read_responses`]) is read into an [`Ask`]: the messages as a chat script takes
//!   them (Hugging Face's, text only: a content part that is not text is refused), the function tools, the tool
//!   choice, a response schema and the sampling settings the script has (`temperature`, `top_p`, `seed`, `stop`). The
//!   penalties, `logit_bias` and Responses' `truncation` are taken and not applied; `prompt_cache_key` and `user` only
//!   keep conversations apart ([`Ask::conversation`]); `logprobs` is refused. Bounds: [`MAX_MESSAGES`],
//!   [`MAX_PROMPT_CHARS`], [`MAX_TOOLS`] tools of names `[A-Za-z0-9_-]{1,64}`, a tool and a schema at most
//!   [`MAX_SCHEMA_BYTES`] and [`MAX_DEPTH`] deep (a chat script makes untrusted text ordinary only that deep) and one the
//!   grammar can hold ([`MAX_REQUIRED`]), [`MAX_STOPS`] stop strings.
//! - **The body** ([`body`]) is the local protocol's (`crate::local::chat::encode`'s shape), sent to the engine through
//!   the protocol's own open, so the engine's permits, the endpoint's slot and the call's bounds apply as to any call:
//!   `max_tokens` (the request's limit, else the model's `max-output`, else [`DEFAULT_OUTPUT`], at most the model's
//!   context), `enable_thinking`, the tools (only for `tool_choice` `auto` with no response schema), a `schema`, the
//!   conversation's `cache` key (the caller's user and client and [`Ask::conversation`], so the conversation's next turn
//!   reuses the key/value cache and no other conversation does) and `neutral_assistant`: the script
//!   makes the added tokens in every message ordinary text, the assistant's too (the caller wrote it), as it does those
//!   of tool results and tool definitions.
//! - **A required tool call** (`tool_choice` `required` or a named function) is held by the script's grammar to a
//!   schema of `{"name": <a tool's>, "arguments": <its parameters>}`, read back here as the call; the template is not
//!   given the tools (its call format is not what the grammar holds to), the system message tells the call instead
//!   ([`forced_note`]). With a response schema and no required call, the reply is held to the schema, so no tool is
//!   offered.
//! - **The reply** ([`Shaper`]) is the facade's events (text, reasoning, tool calls, usage, finish) as the caller's API
//!   gives them: Chat Completions' message or `chat.completion.chunk` deltas ([`ChatChunks`]), Responses' output items
//!   or its events ([`ResponseEvents`]). Reasoning (Qwen3's `<think>`) is `reasoning_content` in Chat Completions (as
//!   llama.cpp, vLLM and DeepSeek give it) and a `reasoning` item in Responses. Without `parallel_tool_calls` only the
//!   first call is kept. The finish: `stop`, `length` (Responses: `incomplete`, `max_output_tokens`), `tool_calls`; a
//!   prompt over the model's context (`context_overflow`) is the error 400 `context_length_exceeded`, logged with that
//!   status and no usage. A stream that fails after it started ends with Chat Completions' error frame, or Responses'
//!   `error` and `response.failed` events.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value as Json};

use super::{invalid, Kind, Outcome, Reply, Respond};
use crate::conf::{ProtocolId, ReasoningLevel};
use crate::provider::{self, pump, sse, CancelToken, ErrorClass, Finish, HttpCall, ProviderError, ProviderEvent};
use crate::registry::Target;
use crate::usage::Usage;

/// The most messages (or input items) of a request.
pub const MAX_MESSAGES: usize = 2048;
/// The most characters of a request's prompt (its messages' text and its tools).
pub const MAX_PROMPT_CHARS: usize = 1 << 20;
/// The most tools of a request (OpenAI's own limit).
pub const MAX_TOOLS: usize = 128;
/// The most bytes of a tool's definition and of a response schema, as JSON.
pub const MAX_SCHEMA_BYTES: usize = 64 * 1024;
/// The deepest a tool's definition, a schema or a call's arguments may nest.
pub const MAX_DEPTH: usize = 16;
/// The most stop strings, and the most characters of one.
pub const MAX_STOPS: usize = 4;
pub const MAX_STOP_CHARS: usize = 256;
/// The most required properties of one object of a schema: the grammar's limit (moqui-ml's `grammar::schema`
/// `MAX_REQUIRED`), checked here so a schema it cannot hold is the caller's 400, not the engine's failure.
pub const MAX_REQUIRED: usize = 64;
/// The most characters of a `prompt_cache_key`.
pub const MAX_CACHE_KEY_CHARS: usize = 128;
/// The output limit of a call that names none, to a model with no `max-output`.
pub const DEFAULT_OUTPUT: u64 = 1024;
/// The context assumed for the output limit while the engine has not said the model's.
pub const UNKNOWN_CONTEXT: u64 = 32_768;

/// How the reply may call the tools.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    /// The model may call one (the tools are offered).
    #[default]
    Auto,
    /// No call: the tools are not offered.
    None,
    /// A call of one of the tools.
    Required,
    /// A call of this tool.
    Named(String),
}

/// A chat request for the built-in engine, read from a Chat Completions or Responses body.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ask {
    /// Hugging Face's chat messages: `role` (`system`, `user`, `assistant`, `tool`) and `content` text, an assistant's
    /// `tool_calls` with object `arguments`, a tool result's `tool_call_id` and `name`.
    pub messages: Vec<Json>,
    /// Chat Completions' function tools: `{"type": "function", "function": {"name", "description", "parameters"}}`.
    pub tools: Vec<Json>,
    pub choice: Choice,
    /// The response schema (`response_format`, `text.format`).
    pub schema: Option<Json>,
    /// `temperature`, `top_p`, `seed`, `stop`, as the chat script takes them.
    pub sampling: Map<String, Json>,
    /// Several calls in one reply (else only the first is kept).
    pub parallel: bool,
    /// Qwen3's thinking ([`thinking`]).
    pub thinking: bool,
    /// The output limit sent ([`output_limit`]).
    pub max_tokens: u64,
    /// OpenAI's `prompt_cache_key` ([`MAX_CACHE_KEY_CHARS`] of `A-Z a-z 0-9 _ - . : @ / + =`).
    pub cache_key: Option<String>,
    /// The request's `user`: the caller's own end user, taken only to keep conversations apart ([`Ask::conversation`]).
    pub end_user: Option<String>,
}

impl Ask {
    /// The conversation's part of the model's key/value cache key: a hash of the request's `prompt_cache_key` when it
    /// gives one, else of the conversation's stable start (the messages up to and with the first user message), and of
    /// its `user`. The gateway puts the caller's user and client before it, so a kept cache (and the `cached_tokens` and
    /// time to first token it shows) is reused only by the same conversation, never by another one of the same client
    /// (a proxy for many end users), which could otherwise probe what that one said and was told.
    pub fn conversation(&self) -> String {
        use sha2::{Digest, Sha256};
        let start = match self.messages.iter().position(|message| message["role"] == "user") {
            Some(first_user) => &self.messages[..=first_user],
            None => {
                let systems = self
                    .messages
                    .iter()
                    .take_while(|message| message["role"] == "system")
                    .count();
                &self.messages[..systems]
            }
        };
        let identity = match &self.cache_key {
            Some(key) => json!({"key": key, "user": self.end_user}),
            None => json!({"start": start, "user": self.end_user}),
        };
        let digest = Sha256::digest(identity.to_string().as_bytes());
        moqui_lib::codec::hex_encode(&digest[..16])
    }

    /// Whether the reply is held to a call of a tool.
    pub fn forced(&self) -> bool {
        matches!(self.choice, Choice::Required | Choice::Named(_)) && !self.tools.is_empty()
    }

    /// The schema the whole reply is held to: a required call's, else the response schema.
    pub fn reply_schema(&self) -> Option<Json> {
        let call = |tool: &Json| {
            let function = &tool["function"];
            json!({"type": "object", "properties": {
                "name": {"const": function["name"]},
                "arguments": function.get("parameters").cloned().unwrap_or_else(|| json!({"type": "object"})),
            }, "required": ["name", "arguments"]})
        };
        match &self.choice {
            Choice::Named(name) => self
                .tools
                .iter()
                .find(|tool| tool["function"]["name"].as_str() == Some(name))
                .map(call),
            Choice::Required if !self.tools.is_empty() => {
                Some(json!({"anyOf": self.tools.iter().map(call).collect::<Vec<_>>()}))
            }
            _ => self.schema.clone(),
        }
    }
}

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

/// The output limit of a call: the request's, else the model's `max-output`, else [`DEFAULT_OUTPUT`]; at most the
/// model's `max-output` and its context (else [`UNKNOWN_CONTEXT`]).
pub fn output_limit(asked: Option<u64>, target: &Target, context: Option<u64>) -> u64 {
    let model = target.model.max_output.map(u64::from);
    let mut limit = asked.or(model).unwrap_or(DEFAULT_OUTPUT);
    if let Some(model) = model {
        limit = limit.min(model);
    }
    limit.min(context.unwrap_or(UNKNOWN_CONTEXT)).max(1)
}

/// Whether the model thinks (Qwen3's `enable_thinking`): the level the request asks for, else the model's `api-config`
/// `enable_thinking`, else the level its feature binds; medium or more thinks.
pub fn thinking(asked: Option<ReasoningLevel>, bound: Option<ReasoningLevel>, target: &Target) -> bool {
    let thinks = |level: ReasoningLevel| {
        matches!(
            level,
            ReasoningLevel::Medium | ReasoningLevel::High | ReasoningLevel::Max
        )
    };
    if let Some(level) = asked {
        return thinks(level);
    }
    let configured = target
        .model
        .api_config
        .as_ref()
        .and_then(|config| config.get("enable_thinking"))
        .and_then(Json::as_bool);
    configured.unwrap_or_else(|| bound.is_some_and(thinks))
}

/// Whether the template offers the tools: only when the reply may call one by its own choice. A required call's grammar
/// holds the reply to the call's JSON, which [`forced_note`] describes instead (the template's own call format, such as
/// `<tool_call>` tags, would be refused by it), and a response schema holds the reply to the schema, so no call could be
/// made.
fn offers_tools(ask: &Ask) -> bool {
    ask.choice == Choice::Auto && ask.schema.is_none() && !ask.tools.is_empty()
}

/// A required call's shape, told the model in the system message: the function(s) it is to call, with their
/// descriptions and parameters, and the JSON its grammar holds the reply to.
fn forced_note(ask: &Ask) -> Option<String> {
    if !ask.forced() {
        return None;
    }
    let functions: Vec<String> = ask
        .tools
        .iter()
        .filter(|tool| match &ask.choice {
            Choice::Named(name) => tool["function"]["name"].as_str() == Some(name),
            _ => true,
        })
        .map(|tool| tool["function"].to_string())
        .collect();
    let what = if functions.len() == 1 {
        "this function"
    } else {
        "one of these functions"
    };
    Some(format!(
        "Answer only with a call of {what}, as the JSON object {{\"name\": <the function's name>, \"arguments\": <an \
         object of its parameters>}} and nothing else.\n\n{}",
        functions.join("\n")
    ))
}

/// The local protocol's chat body for `ask`: the messages (with a required call's [`forced_note`] in the system
/// message), and the options the chat script takes.
pub fn body(ask: &Ask, target: &Target, caller: &str, conversation: &str) -> Json {
    let mut options = ask.sampling.clone();
    options.insert("max_tokens".to_string(), json!(ask.max_tokens));
    options.insert("enable_thinking".to_string(), json!(ask.thinking));
    if offers_tools(ask) {
        options.insert("tools".to_string(), Json::Array(ask.tools.clone()));
    }
    if let Some(schema) = ask.reply_schema() {
        options.insert("schema".to_string(), schema);
    }
    options.insert("cache".to_string(), json!(format!("{caller}\n{conversation}")));
    options.insert("neutral_assistant".to_string(), json!(true));
    let mut messages = ask.messages.clone();
    if let Some(note) = forced_note(ask) {
        match messages.first_mut() {
            Some(first) if first["role"] == "system" => {
                let content = first["content"].as_str().unwrap_or_default();
                first["content"] = json!(format!("{content}\n\n{note}"));
            }
            _ => messages.insert(0, json!({"role": "system", "content": note})),
        }
    }
    json!({
        "model": target.model.name,
        "messages": messages,
        "options": options,
        "caller": caller,
        "stream": true,
    })
}

fn unsupported(param: &str, message: &str) -> Reply {
    invalid(Some(param), "unsupported_value", message)
}

fn bad(param: &str, message: &str) -> Reply {
    invalid(Some(param), "invalid_value", message)
}

/// How deep a value nests.
fn depth(value: &Json) -> usize {
    match value {
        Json::Array(items) => 1 + items.iter().map(depth).max().unwrap_or(0),
        Json::Object(map) => 1 + map.values().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

/// The required properties of the first object in `value` that has more than [`MAX_REQUIRED`] of them.
fn too_many_required(value: &Json) -> Option<usize> {
    match value {
        Json::Object(map) => {
            if let (Some(Json::Object(properties)), Some(Json::Array(required))) =
                (map.get("properties"), map.get("required"))
            {
                let count = properties
                    .keys()
                    .filter(|name| required.iter().any(|entry| entry.as_str() == Some(name.as_str())))
                    .count();
                if count > MAX_REQUIRED {
                    return Some(count);
                }
            }
            map.values().find_map(too_many_required)
        }
        Json::Array(items) => items.iter().find_map(too_many_required),
        _ => None,
    }
}

/// A schema (a tool's parameters, a response schema) within the bounds, and one the grammar can hold.
fn bounded(param: &str, value: &Json) -> Result<(), Reply> {
    if value.to_string().len() > MAX_SCHEMA_BYTES {
        return Err(bad(param, &format!("{param} is over {MAX_SCHEMA_BYTES} bytes of JSON")));
    }
    if depth(value) > MAX_DEPTH {
        return Err(bad(param, &format!("{param} nests more than {MAX_DEPTH} deep")));
    }
    if let Some(count) = too_many_required(value) {
        return Err(bad(
            param,
            &format!("{param} has an object of {count} required properties; at most {MAX_REQUIRED} can be held"),
        ));
    }
    Ok(())
}

/// `prompt_cache_key`: 1 to [`MAX_CACHE_KEY_CHARS`] of `A-Z a-z 0-9 _ - . : @ / + =`.
fn cache_key_of(fields: &Map<String, Json>) -> Result<Option<String>, Reply> {
    match fields.get("prompt_cache_key") {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(key))
            if (1..=MAX_CACHE_KEY_CHARS).contains(&key.len())
                && key
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_-.:@/+=".contains(&byte)) =>
        {
            Ok(Some(key.clone()))
        }
        Some(_) => Err(bad(
            "prompt_cache_key",
            &format!("prompt_cache_key is 1 to {MAX_CACHE_KEY_CHARS} of A-Z a-z 0-9 _ - . : @ / + ="),
        )),
    }
}

/// The request's `user`, when it names one.
fn end_user_of(fields: &Map<String, Json>) -> Option<String> {
    fields
        .get("user")
        .and_then(Json::as_str)
        .filter(|user| !user.is_empty())
        .map(str::to_string)
}

/// A tool name as OpenAI takes one: 1 to 64 of `A-Z a-z 0-9 _ -`.
fn plain_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// The text of a message's content: a string, null, or a list of text parts (`text`, `input_text`, `output_text`,
/// `refusal`), joined.
fn text_of(content: Option<&Json>, at: &str) -> Result<String, Reply> {
    match content {
        None | Some(Json::Null) => Ok(String::new()),
        Some(Json::String(text)) => Ok(text.clone()),
        Some(Json::Array(parts)) => {
            let mut text = String::new();
            for part in parts {
                let kind = part.get("type").and_then(Json::as_str).unwrap_or_default();
                let piece = match kind {
                    "text" | "input_text" | "output_text" => part.get("text").and_then(Json::as_str),
                    "refusal" => part.get("refusal").and_then(Json::as_str),
                    _ => {
                        return Err(invalid(
                            Some("messages"),
                            "unsupported_content",
                            &format!(
                                "{at} has a content part of type {kind:?}: the built-in engine's chat models read text only"
                            ),
                        ))
                    }
                };
                let Some(piece) = piece else {
                    return Err(bad("messages", &format!("{at} has a text part with no text")));
                };
                text.push_str(piece);
            }
            Ok(text)
        }
        Some(_) => Err(bad(
            "messages",
            &format!("{at}'s content is not text or a list of parts"),
        )),
    }
}

/// Arguments given as JSON text (a call the caller sends back), as the object a chat script takes.
fn arguments_of(raw: Option<&Json>, at: &str) -> Result<Json, Reply> {
    let value = match raw {
        None | Some(Json::Null) => json!({}),
        Some(Json::String(text)) if text.trim().is_empty() => json!({}),
        Some(Json::String(text)) => serde_json::from_str::<Json>(text)
            .map_err(|_| bad("messages", &format!("{at}'s arguments are not JSON")))?,
        Some(value @ Json::Object(_)) => value.clone(),
        Some(_) => return Err(bad("messages", &format!("{at}'s arguments are not a JSON object"))),
    };
    if !value.is_object() {
        return Err(bad("messages", &format!("{at}'s arguments are not a JSON object")));
    }
    if depth(&value) > MAX_DEPTH {
        return Err(bad(
            "messages",
            &format!("{at}'s arguments nest more than {MAX_DEPTH} deep"),
        ));
    }
    Ok(value)
}

/// A function tool as the chat script takes it, from its name, description and parameters.
fn tool_of(name: &str, description: Option<&Json>, parameters: Option<&Json>, at: usize) -> Result<Json, Reply> {
    if !plain_name(name) {
        return Err(bad(
            "tools",
            &format!("tools[{at}]'s name must be 1 to 64 letters, digits, '_' or '-'"),
        ));
    }
    let parameters = parameters
        .filter(|value| !value.is_null())
        .cloned()
        .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
    if !parameters.is_object() {
        return Err(bad("tools", &format!("tools[{at}]'s parameters are not a JSON schema")));
    }
    let description = description.and_then(Json::as_str).unwrap_or_default();
    let tool = json!({"type": "function", "function": {
        "name": name, "description": description, "parameters": parameters}});
    bounded("tools", &tool)?;
    Ok(tool)
}

/// The tools, each of the API's shape (`check_tools` saw they are named functions).
fn tools_of(kind: Kind, fields: &Map<String, Json>) -> Result<Vec<Json>, Reply> {
    let Some(tools) = fields.get("tools").and_then(Json::as_array) else {
        return Ok(Vec::new());
    };
    if tools.len() > MAX_TOOLS {
        return Err(bad("tools", &format!("at most {MAX_TOOLS} tools")));
    }
    let mut out = Vec::new();
    for (at, tool) in tools.iter().enumerate() {
        let function = match kind {
            Kind::Chat => &tool["function"],
            _ => tool,
        };
        let name = function.get("name").and_then(Json::as_str).unwrap_or_default();
        if out
            .iter()
            .any(|seen: &Json| seen["function"]["name"].as_str() == Some(name))
        {
            return Err(bad("tools", &format!("tools[{at}]'s name {name} is a second tool's")));
        }
        out.push(tool_of(
            name,
            function.get("description"),
            function.get("parameters"),
            at,
        )?);
    }
    Ok(out)
}

/// `tool_choice`: `auto`, `none`, `required`, or a named function (Chat Completions' `{"type": "function",
/// "function": {"name"}}`, Responses' `{"type": "function", "name"}`) of a tool offered.
fn choice_of(fields: &Map<String, Json>, tools: &[Json]) -> Result<Choice, Reply> {
    let choice = match fields.get("tool_choice") {
        None | Some(Json::Null) => Choice::Auto,
        Some(Json::String(choice)) => match choice.as_str() {
            "auto" => Choice::Auto,
            "none" => Choice::None,
            "required" => Choice::Required,
            other => {
                return Err(unsupported(
                    "tool_choice",
                    &format!("tool_choice {other:?} is not auto, none or required"),
                ))
            }
        },
        Some(Json::Object(choice)) if choice.get("type").and_then(Json::as_str) == Some("function") => {
            let name = choice
                .get("function")
                .and_then(|function| function.get("name"))
                .or_else(|| choice.get("name"))
                .and_then(Json::as_str)
                .unwrap_or_default();
            Choice::Named(name.to_string())
        }
        Some(_) => return Err(unsupported("tool_choice", "tool_choice names a function tool only")),
    };
    match &choice {
        Choice::Required if tools.is_empty() => Err(bad("tool_choice", "tool_choice required needs tools")),
        Choice::Named(name) if !tools.iter().any(|tool| tool["function"]["name"].as_str() == Some(name)) => Err(bad(
            "tool_choice",
            &format!("tool_choice names {name:?}, which is not a tool offered"),
        )),
        _ => Ok(choice),
    }
}

/// A response format: `text` (none), `json_object` (any object) or `json_schema` (its schema), of
/// `response_format` (Chat Completions: the schema under `json_schema`) or `text.format` (Responses: beside `type`).
fn schema_of(format: Option<&Json>, param: &str) -> Result<Option<Json>, Reply> {
    let Some(format) = format.filter(|format| !format.is_null()) else {
        return Ok(None);
    };
    match format.get("type").and_then(Json::as_str) {
        Some("text") => Ok(None),
        Some("json_object") => Ok(Some(json!({"type": "object"}))),
        Some("json_schema") => {
            let schema = format
                .get("json_schema")
                .map_or_else(|| format.get("schema"), |inner| inner.get("schema"))
                .filter(|schema| schema.is_object())
                .ok_or_else(|| bad(param, &format!("{param} json_schema has no schema")))?;
            bounded(param, schema)?;
            Ok(Some(schema.clone()))
        }
        _ => Err(unsupported(
            param,
            &format!("{param} is text, json_object or json_schema"),
        )),
    }
}

/// `temperature` (0 to 2), `top_p` (above 0, at most 1), `seed` (a whole number) and `stop` (a string or at most
/// [`MAX_STOPS`] of them), as the chat script takes them.
fn sampling_of(fields: &Map<String, Json>) -> Result<Map<String, Json>, Reply> {
    let mut out = Map::new();
    let number = |key: &str| fields.get(key).filter(|value| !value.is_null());
    if let Some(value) = number("temperature") {
        let ok = value.as_f64().is_some_and(|value| (0.0..=2.0).contains(&value));
        if !ok {
            return Err(bad("temperature", "temperature is a number from 0 to 2"));
        }
        out.insert("temperature".to_string(), value.clone());
    }
    if let Some(value) = number("top_p") {
        let ok = value.as_f64().is_some_and(|value| value > 0.0 && value <= 1.0);
        if !ok {
            return Err(bad("top_p", "top_p is a number above 0, at most 1"));
        }
        out.insert("top_p".to_string(), value.clone());
    }
    if let Some(value) = number("seed") {
        let Some(seed) = value.as_i64() else {
            return Err(bad("seed", "seed is a whole number"));
        };
        // the script's sampler takes a 32-bit seed
        out.insert("seed".to_string(), json!(seed.rem_euclid(1 << 32)));
    }
    let stops: Vec<&Json> = match fields.get("stop") {
        None | Some(Json::Null) => Vec::new(),
        Some(Json::Array(stops)) => stops.iter().collect(),
        Some(stop) => vec![stop],
    };
    if stops.len() > MAX_STOPS {
        return Err(bad("stop", &format!("at most {MAX_STOPS} stop strings")));
    }
    let mut kept = Vec::new();
    for stop in stops {
        let text = stop
            .as_str()
            .filter(|text| !text.is_empty() && text.chars().count() <= MAX_STOP_CHARS);
        let Some(text) = text else {
            return Err(bad(
                "stop",
                &format!("a stop string is text of 1 to {MAX_STOP_CHARS} characters"),
            ));
        };
        kept.push(json!(text));
    }
    if !kept.is_empty() {
        out.insert("stop".to_string(), Json::Array(kept));
    }
    Ok(out)
}

/// The request's own bounds: its messages' count and its prompt's characters.
fn check_size(count: usize, prompt_chars: usize) -> Result<(), Reply> {
    if count > MAX_MESSAGES {
        return Err(bad("messages", &format!("at most {MAX_MESSAGES} messages")));
    }
    if prompt_chars > MAX_PROMPT_CHARS {
        return Err(invalid(
            Some("messages"),
            "context_length_exceeded",
            &format!("the prompt is over {MAX_PROMPT_CHARS} characters, more than a built-in model reads"),
        ));
    }
    Ok(())
}

/// The tool names of the calls in `messages` by their ids, for the tool results that name a call by id only.
fn call_names(messages: &[Json]) -> HashMap<String, String> {
    messages
        .iter()
        .filter_map(|message| message.get("tool_calls").and_then(Json::as_array))
        .flatten()
        .filter_map(|call| {
            Some((
                call.get("id")?.as_str()?.to_string(),
                call.pointer("/function/name")?.as_str()?.to_string(),
            ))
        })
        .collect()
}

/// A tool result's message, its tool's name from the call it answers.
fn tool_result(id: &str, content: String, messages: &[Json]) -> Json {
    let name = call_names(messages).remove(id);
    json!({"role": "tool", "content": content, "tool_call_id": id, "name": name})
}

/// A Chat Completions request (`prepare`'s checked fields) as an [`Ask`], its limit and thinking still to be set.
///
/// # Errors
///
/// The 400 naming what the built-in engine does not take.
pub fn read_chat(fields: &Map<String, Json>, prompt_chars: usize) -> Result<Ask, Reply> {
    if fields.get("logprobs").and_then(Json::as_bool) == Some(true)
        || fields.get("top_logprobs").is_some_and(|value| !value.is_null())
    {
        return Err(unsupported("logprobs", "the built-in engine gives no logprobs"));
    }
    let given = fields
        .get("messages")
        .and_then(Json::as_array)
        .cloned()
        .unwrap_or_default();
    check_size(given.len(), prompt_chars)?;
    let mut messages: Vec<Json> = Vec::new();
    for (index, message) in given.iter().enumerate() {
        let at = format!("messages[{index}]");
        let role = message.get("role").and_then(Json::as_str).unwrap_or_default();
        let content = text_of(message.get("content"), &at)?;
        let item = match role {
            "system" | "developer" => json!({"role": "system", "content": content}),
            "user" => json!({"role": "user", "content": content}),
            "assistant" => {
                let mut calls = Vec::new();
                for (number, call) in message
                    .get("tool_calls")
                    .and_then(Json::as_array)
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    let at = format!("{at}.tool_calls[{number}]");
                    let id = call.get("id").and_then(Json::as_str).unwrap_or_default();
                    let name = call
                        .pointer("/function/name")
                        .and_then(Json::as_str)
                        .unwrap_or_default();
                    if id.is_empty() || !plain_name(name) {
                        return Err(bad("messages", &format!("{at} needs an id and a function name")));
                    }
                    let arguments = arguments_of(call.pointer("/function/arguments"), &at)?;
                    calls.push(json!({"id": id, "type": "function",
                        "function": {"name": name, "arguments": arguments}}));
                }
                let mut item = json!({"role": "assistant", "content": content});
                if !calls.is_empty() {
                    item["tool_calls"] = Json::Array(calls);
                }
                item
            }
            "tool" => {
                let id = message.get("tool_call_id").and_then(Json::as_str).unwrap_or_default();
                if id.is_empty() {
                    return Err(bad("messages", &format!("{at} needs a tool_call_id")));
                }
                tool_result(id, content, &messages)
            }
            other => {
                return Err(bad(
                    "messages",
                    &format!("{at}'s role {other:?} is not system, developer, user, assistant or tool"),
                ))
            }
        };
        messages.push(item);
    }
    let tools = tools_of(Kind::Chat, fields)?;
    let choice = choice_of(fields, &tools)?;
    Ok(Ask {
        messages,
        choice,
        schema: schema_of(fields.get("response_format"), "response_format")?,
        sampling: sampling_of(fields)?,
        parallel: fields.get("parallel_tool_calls").and_then(Json::as_bool) != Some(false),
        tools,
        thinking: false,
        max_tokens: DEFAULT_OUTPUT,
        cache_key: cache_key_of(fields)?,
        end_user: end_user_of(fields),
    })
}

/// A Responses request (`prepare`'s checked fields) as an [`Ask`]: `instructions` first, then `input` (a text, or
/// messages, `function_call` and `function_call_output` items; `reasoning` items are left out).
///
/// # Errors
///
/// The 400 naming what the built-in engine does not take.
pub fn read_responses(fields: &Map<String, Json>, prompt_chars: usize) -> Result<Ask, Reply> {
    let mut messages: Vec<Json> = Vec::new();
    if let Some(instructions) = fields.get("instructions").and_then(Json::as_str) {
        messages.push(json!({"role": "system", "content": instructions}));
    }
    match fields.get("input") {
        Some(Json::String(text)) => messages.push(json!({"role": "user", "content": text})),
        Some(Json::Array(items)) => {
            check_size(items.len(), prompt_chars)?;
            for (index, item) in items.iter().enumerate() {
                let at = format!("input[{index}]");
                let kind = item
                    .get("type")
                    .and_then(Json::as_str)
                    .unwrap_or(if item.get("role").is_some() { "message" } else { "" });
                match kind {
                    "message" => {
                        let content = text_of(item.get("content"), &at)?;
                        let role = match item.get("role").and_then(Json::as_str).unwrap_or_default() {
                            "system" | "developer" => "system",
                            "user" => "user",
                            "assistant" => "assistant",
                            other => {
                                return Err(bad(
                                    "input",
                                    &format!("{at}'s role {other:?} is not system, developer, user or assistant"),
                                ))
                            }
                        };
                        messages.push(json!({"role": role, "content": content}));
                    }
                    "function_call" => {
                        let id = item.get("call_id").and_then(Json::as_str).unwrap_or_default();
                        let name = item.get("name").and_then(Json::as_str).unwrap_or_default();
                        if id.is_empty() || !plain_name(name) {
                            return Err(bad("input", &format!("{at} needs a call_id and a name")));
                        }
                        let call = json!({"id": id, "type": "function", "function": {
                            "name": name, "arguments": arguments_of(item.get("arguments"), &at)?}});
                        // a reply's calls are one assistant message, after its text
                        match messages.last_mut() {
                            Some(last) if last["role"] == "assistant" => match last.get_mut("tool_calls") {
                                Some(Json::Array(calls)) => calls.push(call),
                                _ => last["tool_calls"] = json!([call]),
                            },
                            _ => messages.push(json!({"role": "assistant", "content": "", "tool_calls": [call]})),
                        }
                    }
                    "function_call_output" => {
                        let id = item.get("call_id").and_then(Json::as_str).unwrap_or_default();
                        if id.is_empty() {
                            return Err(bad("input", &format!("{at} needs a call_id")));
                        }
                        let content = text_of(item.get("output"), &at)?;
                        let result = tool_result(id, content, &messages);
                        messages.push(result);
                    }
                    "reasoning" => {}
                    other => {
                        return Err(unsupported(
                            "input",
                            &format!("{at} is of type {other:?}: the built-in engine takes messages, function calls and their outputs"),
                        ))
                    }
                }
            }
        }
        _ => {}
    }
    check_size(messages.len(), prompt_chars)?;
    let tools = tools_of(Kind::Responses, fields)?;
    let choice = choice_of(fields, &tools)?;
    Ok(Ask {
        messages,
        choice,
        schema: schema_of(fields.get("text").and_then(|text| text.get("format")), "text.format")?,
        sampling: sampling_of(fields)?,
        parallel: fields.get("parallel_tool_calls").and_then(Json::as_bool) != Some(false),
        tools,
        thinking: false,
        max_tokens: DEFAULT_OUTPUT,
        cache_key: cache_key_of(fields)?,
        end_user: end_user_of(fields),
    })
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
    pub fn push(&mut self, event: ProviderEvent, out: &mut Vec<Out>) {
        match event {
            ProviderEvent::Text { delta, .. } => {
                self.output_chars += delta.chars().count();
                if self.forced {
                    self.held.push_str(&delta);
                } else if !delta.is_empty() {
                    out.push(Out::Text(delta));
                }
            }
            ProviderEvent::Reasoning { delta } => {
                self.output_chars += delta.chars().count();
                if !delta.is_empty() {
                    out.push(Out::Reasoning(delta));
                }
            }
            ProviderEvent::ToolStart { call_id, name, .. } => {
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
            ProviderEvent::ToolArgs { delta, .. } => {
                self.output_chars += delta.chars().count();
                if let Some(index) = self.passing {
                    out.push(Out::Args { index, delta });
                }
            }
            ProviderEvent::ToolEnd { .. } => self.passing = None,
            ProviderEvent::Usage(usage) => self.usage = usage,
            ProviderEvent::UsageEstimated => self.estimated = true,
            ProviderEvent::Finish(finish) => self.finish = Some(finish),
            ProviderEvent::Started { .. } | ProviderEvent::Replay(_) => {}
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
                        id: format!("call_{:x}", super::run_serial() & 0xffff_ffff_ffff),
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

/// The time now, in seconds.
fn now_seconds() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// A short id of `prefix`.
fn new_id(prefix: &str) -> String {
    format!("{prefix}{:016x}", super::run_serial())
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
    pub fn fail(&mut self, error: &Json) -> Vec<String> {
        let mut out = Vec::new();
        self.begin(&mut out);
        let (code, message) = (&error["code"], &error["message"]);
        out.push(self.event(
            "error",
            json!({"code": code, "message": message, "param": error["param"]}),
        ));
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

/// The reply to a prompt over the model's context.
pub fn context_reply() -> Reply {
    invalid(
        Some("messages"),
        "context_length_exceeded",
        "the prompt is over the model's context window",
    )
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
        let mut pieces: Vec<Out> = Vec::new();
        let mut first_byte_ms = None;
        let (mut gone, mut failure) = (false, None::<String>);
        // a frame's pieces, written (a stream) or kept (a whole answer); false when the caller is gone
        let mut handle = |frame: &sse::Frame, respond: &mut dyn Respond| -> bool {
            let mut raw = Vec::new();
            decoder.frame(frame, &mut raw);
            let mut outs = Vec::new();
            for event in raw {
                shaper.push(event, &mut outs);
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
        outcome.usage = shaper.usage;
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
            None => shaper.finish.take().unwrap_or_else(|| {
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
                let frames = if chat {
                    vec![format!("data: {}\n\n", reply.body)]
                } else {
                    let body: Json = serde_json::from_str(&reply.body).unwrap_or_default();
                    events.fail(&body["error"])
                };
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
                refuse(&mut outcome, error, context_reply(), respond);
            }
            mut finish => {
                let mut tail = Vec::new();
                shaper.finish = Some(finish);
                shaper.end(&mut tail);
                finish = shaper.finish.take().unwrap_or(Finish::Stop);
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
