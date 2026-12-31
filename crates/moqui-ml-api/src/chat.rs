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

//! A chat request read for a model on the built-in engine (plans/archive/Machine-Learning.md §2.11; docs/ai/Gateway.md,
//! "Chat on the built-in engine"), and the local protocol's chat body made of it.
//!
//! - **The request** ([`read_chat`], [`read_responses`]) is read into an [`Ask`]: the messages as a chat script takes
//!   them (Hugging Face's; an image in a user's message or a tool's result is given whole, as a `data:` URL, and any
//!   other part that is not text is refused), the function tools, the tool
//!   choice, a response schema and the sampling settings the script has (`temperature`, `top_p`, `seed`, `stop`). The
//!   penalties, `logit_bias` and Responses' `truncation` are taken and not applied; `prompt_cache_key` and `user` only
//!   keep conversations apart ([`Ask::conversation`]); `logprobs` is refused. Bounds: [`MAX_MESSAGES`],
//!   [`MAX_PROMPT_CHARS`], [`MAX_TOOLS`] tools of names `[A-Za-z0-9_-]{1,64}`, a tool and a schema at most
//!   [`MAX_SCHEMA_BYTES`] and [`MAX_DEPTH`] deep (a chat script makes untrusted text ordinary only that deep) and one the
//!   grammar can hold ([`MAX_REQUIRED`]), [`MAX_STOPS`] stop strings.
//! - **The body** ([`body`]) is the local protocol's: the options of the request's reasoning level on the model
//!   ([`Ask::reason`]) under its sampling, `max_tokens` (the caller's [`output_limit`]), `enable_thinking`, the tools (only for `tool_choice` `auto` with no response schema), a `schema`, the cache's namespace (`cache`: the
//!   caller's own and [`Ask::conversation`]) with `cache_whole`, so a kept cache is reused only by a prompt that starts
//!   with all of its messages (a conversation's next turn, never another conversation however alike its start), and
//!   `neutral_assistant`: the script makes the added tokens in every message ordinary text, the assistant's too (the
//!   caller wrote it), as it does those of tool results and tool definitions.
//! - **A required tool call** (`tool_choice` `required` or a named function) is held by the script's grammar to a
//!   schema of `{"name": <a tool's>, "arguments": <its parameters>}`, read back as the call
//!   ([`crate::answer::Shaper`]); the template is not given the tools (its call format is not what the grammar holds
//!   to), the system message tells the call instead ([`forced_note`]). With a response schema and no required call, the
//!   reply is held to the schema, so no tool is offered.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value as Json};

use crate::images::Images;
use crate::request::{Effort, Kind};
use crate::ApiError;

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
    /// `tool_calls` with object `arguments`, a tool result's `tool_call_id` and `name`. The content of a user's message
    /// or a tool's result with images is a list of parts, `{"type": "text", "text"}` and `{"type": "image", "image"}`
    /// with the image's place in [`Ask::images`], or `{"type": "audio", "audio"}` with a sound's.
    pub messages: Vec<Json>,
    /// The images' files and the sounds', not decoded nor held to any limit here.
    pub images: Vec<Vec<u8>>,
    /// How many of [`Ask::images`] are sounds, which few models hear.
    pub sounds: usize,
    /// Chat Completions' function tools: `{"type": "function", "function": {"name", "description", "parameters"}}`.
    pub tools: Vec<Json>,
    pub choice: Choice,
    /// The response schema (`response_format`, `text.format`).
    pub schema: Option<Json>,
    /// `temperature`, `top_p`, `seed`, `stop`, as the chat script takes them.
    pub sampling: Map<String, Json>,
    /// Several calls in one reply (else only the first is kept).
    pub parallel: bool,
    /// Qwen3's thinking ([`Ask::reason`]).
    pub thinking: bool,
    /// The options the request's reasoning level gives the chat script (its model's own patch for the level, such as
    /// Qwen4's `{"reasoning_effort": "high"}`; [`Ask::reason`]), under the body's own fields.
    pub options: Map<String, Json>,
    /// The output limit sent ([`output_limit`]).
    pub max_tokens: u64,
    /// OpenAI's `prompt_cache_key` ([`MAX_CACHE_KEY_CHARS`] of `A-Z a-z 0-9 _ - . : @ / + =`).
    pub cache_key: Option<String>,
    /// The request's `user`: the caller's own end user, taken only to keep conversations apart ([`Ask::conversation`]).
    pub end_user: Option<String>,
}

impl Ask {
    /// The caller's part of the model's key/value cache namespace: a hash of the request's `prompt_cache_key` and its
    /// `user` (empty for neither). The gateway puts the caller's user and client before it, and the chat script keeps
    /// several conversations in a namespace and gives one's cache only to a prompt that starts with all of its messages
    /// (`cache_whole`), so a conversation's next turn reuses it and no other conversation can probe what it said or
    /// was told through `cached_tokens` or the time to the first token, however alike their starts.
    pub fn conversation(&self) -> String {
        use sha2::{Digest, Sha256};
        let identity = json!({"key": self.cache_key, "user": self.end_user});
        let digest = Sha256::digest(identity.to_string().as_bytes());
        crate::hex(&digest[..16])
    }

    /// The reasoning `effort` the request asks for on a model whose levels are `levels` (a JSON object of options for
    /// each of `none`, `low`, `medium`, `high` and `max`: a catalog entry's `agent.reasoning`, or a model's
    /// `<reasoning>` patches), as the server's local endpoint applies a model's `<reasoning>` patch. The level's options
    /// go to the chat script ([`Ask::options`]), under the body's own fields ([`body`]: the sampling, `max_tokens`,
    /// `enable_thinking`, the cache's), and without `tools` and `schema`, which only the request gives. It thinks as
    /// they say (`enable_thinking`, else a `reasoning_effort` other than `off` or `none`), else at medium effort or
    /// more. No effort asked is no thinking and no options.
    pub fn reason(&mut self, effort: Option<Effort>, levels: Option<&Map<String, Json>>) {
        self.options.clear();
        let Some(effort) = effort else {
            self.thinking = false;
            return;
        };
        if let Some(Json::Object(patch)) = levels.and_then(|levels| levels.get(effort.level())) {
            self.options.clone_from(patch);
            self.options.remove("tools");
            self.options.remove("schema");
        }
        let effort_said = self
            .options
            .get("reasoning_effort")
            .and_then(Json::as_str)
            .map(|said| said != "off" && said != "none");
        let said = self
            .options
            .get("enable_thinking")
            .and_then(Json::as_bool)
            .or(effort_said);
        self.thinking = said.unwrap_or_else(|| effort.thinks());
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

/// The output limit of a call: the request's (`asked`), else the model's own (`model`), else [`DEFAULT_OUTPUT`]; at
/// most the model's own and its context (else [`UNKNOWN_CONTEXT`]).
pub fn output_limit(asked: Option<u64>, model: Option<u64>, context: Option<u64>) -> u64 {
    let mut limit = asked.or(model).unwrap_or(DEFAULT_OUTPUT);
    if let Some(model) = model {
        limit = limit.min(model);
    }
    limit.min(context.unwrap_or(UNKNOWN_CONTEXT)).max(1)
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

/// The templates that replay reasoning before commentary and tool calls. Use the resolved model,
/// never a caller's alias.
pub fn replays_reasoning(model: &str) -> bool {
    model.starts_with("muse-glimmer-") || model.starts_with("nemochonk-")
}

/// The local protocol's chat body for `ask` to `model`: the messages (with a required call's [`forced_note`] in the
/// system message), and the options the chat script takes; the cache's namespace is `caller` and `conversation`.
pub fn body(ask: &Ask, model: &str, caller: &str, conversation: &str) -> Json {
    let mut options = ask.options.clone();
    options.extend(ask.sampling.clone());
    options.insert("max_tokens".to_string(), json!(ask.max_tokens));
    options.insert("enable_thinking".to_string(), json!(ask.thinking));
    if offers_tools(ask) {
        options.insert("tools".to_string(), Json::Array(ask.tools.clone()));
    }
    if let Some(schema) = ask.reply_schema() {
        options.insert("schema".to_string(), schema);
    }
    options.insert("cache".to_string(), json!(format!("{caller}\n{conversation}")));
    options.insert("cache_whole".to_string(), json!(true));
    options.insert("neutral_assistant".to_string(), json!(true));
    let mut messages = ask.messages.clone();
    if !replays_reasoning(model) {
        for message in &mut messages {
            if let Some(map) = message.as_object_mut() {
                map.remove("reasoning_content");
            }
        }
    }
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
        "model": model,
        "messages": messages,
        "options": options,
        "caller": caller,
        "stream": true,
    })
}

fn unsupported(param: &str, message: &str) -> ApiError {
    ApiError::invalid(Some(param), "unsupported_value", message)
}

fn bad(param: &str, message: &str) -> ApiError {
    ApiError::invalid(Some(param), "invalid_value", message)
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
                let required: HashSet<&str> = required.iter().filter_map(Json::as_str).collect();
                let count = properties
                    .keys()
                    .filter(|name| required.contains(name.as_str()))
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
fn bounded(param: &str, value: &Json) -> Result<(), ApiError> {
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
fn cache_key_of(fields: &Map<String, Json>) -> Result<Option<String>, ApiError> {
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

/// The content of a user's message or a tool's result: its text as [`text_of`] has it, or with images or sounds a list
/// of its parts, their bytes put in `images`.
fn content_of(content: Option<&Json>, at: &str, images: &mut Images) -> Result<Json, ApiError> {
    let is_image = |part: &Json| matches!(part["type"].as_str(), Some("image_url" | "input_image"));
    let parts = content
        .and_then(Json::as_array)
        .filter(|parts| parts.iter().any(|part| is_image(part) || part["type"] == "input_audio"));
    let Some(parts) = parts else {
        return Ok(json!(text_of(content, at)?));
    };
    let mut out = Vec::new();
    for part in parts {
        if is_image(part) {
            out.push(images.take(part, at)?);
            continue;
        }
        if part["type"] == "input_audio" {
            out.push(images.take_sound(part, at)?);
            continue;
        }
        let text = text_of(Some(&json!([part])), at)?;
        if !text.is_empty() {
            out.push(json!({"type": "text", "text": text}));
        }
    }
    Ok(Json::Array(out))
}

/// The text of a message's content: a string, null, or a list of text parts (`text`, `input_text`, `output_text`,
/// `refusal`), joined.
fn text_of(content: Option<&Json>, at: &str) -> Result<String, ApiError> {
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
                        return Err(ApiError::invalid(
                            Some("messages"),
                            "unsupported_content",
                            &format!(
                            "{at} has a content part of type {kind:?}: the built-in engine's chat models read text, \
                                 and images in a user's message or a tool's result"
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
fn arguments_of(raw: Option<&Json>, at: &str) -> Result<Json, ApiError> {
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
fn tool_of(name: &str, description: Option<&Json>, parameters: Option<&Json>, at: usize) -> Result<Json, ApiError> {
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
fn tools_of(kind: Kind, fields: &Map<String, Json>) -> Result<Vec<Json>, ApiError> {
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
fn choice_of(fields: &Map<String, Json>, tools: &[Json]) -> Result<Choice, ApiError> {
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
fn schema_of(format: Option<&Json>, param: &str) -> Result<Option<Json>, ApiError> {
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
fn sampling_of(fields: &Map<String, Json>) -> Result<Map<String, Json>, ApiError> {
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
fn check_size(count: usize, prompt_chars: usize) -> Result<(), ApiError> {
    if count > MAX_MESSAGES {
        return Err(bad("messages", &format!("at most {MAX_MESSAGES} messages")));
    }
    if prompt_chars > MAX_PROMPT_CHARS {
        return Err(ApiError::invalid(
            Some("messages"),
            "context_length_exceeded",
            &format!("the prompt is over {MAX_PROMPT_CHARS} characters, more than a built-in model reads"),
        ));
    }
    Ok(())
}

/// The tool names of a request's calls by their ids, filled as its messages are read, for the tool results that name a
/// call by id only: the last call before a result with its id.
type CallNames<'a> = HashMap<&'a str, &'a str>;

/// A tool result's message, its tool's name from the call it answers.
fn tool_result(id: &str, content: Json, names: &CallNames<'_>) -> Json {
    json!({"role": "tool", "content": content, "tool_call_id": id, "name": names.get(id)})
}

/// A Chat Completions request ([`crate::request::prepare`]'s checked fields) as an [`Ask`], its limit and thinking
/// still to be set. Its prompt's characters are counted here ([`crate::request::prompt_chars`]) for the bound.
///
/// # Errors
///
/// The 400 naming what the built-in engine does not take.
pub fn read_chat(fields: &Map<String, Json>) -> Result<Ask, ApiError> {
    let prompt_chars = crate::request::prompt_chars(Kind::Chat, fields);
    if fields.get("logprobs").and_then(Json::as_bool) == Some(true)
        || fields.get("top_logprobs").is_some_and(|value| !value.is_null())
    {
        return Err(unsupported("logprobs", "the built-in engine gives no logprobs"));
    }
    let given = fields
        .get("messages")
        .and_then(Json::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    check_size(given.len(), prompt_chars)?;
    let mut messages: Vec<Json> = Vec::new();
    let mut names = CallNames::new();
    let mut images = Images::default();
    for (index, message) in given.iter().enumerate() {
        let at = format!("messages[{index}]");
        let role = message.get("role").and_then(Json::as_str).unwrap_or_default();
        let content = match role {
            "user" | "tool" => content_of(message.get("content"), &at, &mut images)?,
            _ => json!(text_of(message.get("content"), &at)?),
        };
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
                    names.insert(id, name);
                    calls.push(json!({"id": id, "type": "function",
                        "function": {"name": name, "arguments": arguments}}));
                }
                let mut item = json!({"role": "assistant", "content": content});
                if let Some(text) = message.get("reasoning_content").and_then(Json::as_str) {
                    item["reasoning_content"] = json!(text);
                }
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
                tool_result(id, content, &names)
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
        sounds: images.sounds,
        images: images.bytes,
        choice,
        schema: schema_of(fields.get("response_format"), "response_format")?,
        sampling: sampling_of(fields)?,
        parallel: fields.get("parallel_tool_calls").and_then(Json::as_bool) != Some(false),
        tools,
        thinking: false,
        options: Map::new(),
        max_tokens: DEFAULT_OUTPUT,
        cache_key: cache_key_of(fields)?,
        end_user: end_user_of(fields),
    })
}

/// A Responses request ([`crate::request::prepare`]'s checked fields) as an [`Ask`]: `instructions` first, then `input`
/// (a text, or messages, `function_call` and `function_call_output` items; `reasoning` items are left out). Its
/// prompt's characters are counted here ([`crate::request::prompt_chars`]) for the bound.
///
/// # Errors
///
/// The 400 naming what the built-in engine does not take.
pub fn read_responses(fields: &Map<String, Json>) -> Result<Ask, ApiError> {
    responses_ask(fields).map_err(|error| ApiError {
        // what reads a message's parts names Chat Completions' field
        param: error.param.map(|param| {
            if param == "messages" {
                "input".to_string()
            } else {
                param
            }
        }),
        ..error
    })
}

/// The field of a request of `kind` that its messages are in, which an error about one names.
pub fn messages_field(kind: Kind) -> &'static str {
    if kind == Kind::Responses {
        "input"
    } else {
        "messages"
    }
}

fn responses_ask(fields: &Map<String, Json>) -> Result<Ask, ApiError> {
    let prompt_chars = crate::request::prompt_chars(Kind::Responses, fields);
    let mut messages: Vec<Json> = Vec::new();
    let mut names = CallNames::new();
    let mut images = Images::default();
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
                        let content = match role {
                            "user" => content_of(item.get("content"), &at, &mut images)?,
                            _ => json!(text_of(item.get("content"), &at)?),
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
                        names.insert(id, name);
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
                        let content = content_of(item.get("output"), &at, &mut images)?;
                        messages.push(tool_result(id, content, &names));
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
        sounds: images.sounds,
        images: images.bytes,
        choice,
        schema: schema_of(fields.get("text").and_then(|text| text.get("format")), "text.format")?,
        sampling: sampling_of(fields)?,
        parallel: fields.get("parallel_tool_calls").and_then(Json::as_bool) != Some(false),
        tools,
        thinking: false,
        options: Map::new(),
        max_tokens: DEFAULT_OUTPUT,
        cache_key: cache_key_of(fields)?,
        end_user: end_user_of(fields),
    })
}

/// The refusal of a prompt over the model's context.
pub fn context_error() -> ApiError {
    ApiError::invalid(
        Some("messages"),
        "context_length_exceeded",
        "the prompt is over the model's context window",
    )
}

#[cfg(test)]
#[path = "chat_tests.rs"]
mod tests;
