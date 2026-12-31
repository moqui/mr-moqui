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

//! A request's body checked for its API (docs/ai/Gateway.md, "Requests"): a JSON object of the API's allowlisted fields
//! ([`Kind::fields`]; any other is 400 `unsupported_parameter`, so nothing a caller sends reaches another API or a base
//! URL) with a `model` and the content the API needs, one choice (`n` 1), output limits that are whole numbers,
//! function tools only (no tool runs where the model is), and the characters of its prompt for an estimate of its
//! tokens.

use serde_json::{json, Map, Value as Json};

use crate::audio::{check_speech, Audio};
use crate::ApiError;

/// The output limit fields of the APIs.
pub const OUTPUT_LIMITS: [&str; 3] = ["max_tokens", "max_completion_tokens", "max_output_tokens"];

/// The APIs a request is read for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Chat,
    Responses,
    Embeddings,
    /// `POST /audio/transcriptions`, a multipart form ([`crate::audio::check_parts`]).
    Transcriptions,
    /// `POST /audio/speech`: text in, audio out.
    Speech,
    /// `POST /images/generations`: text in, an image out ([`crate::making`]).
    Images,
    /// `POST /images/edits`, a multipart form: images and text in, an image out ([`crate::edits`]).
    ImageEdits,
}

impl Kind {
    /// The request fields taken; any other is refused.
    pub fn fields(self) -> &'static [&'static str] {
        match self {
            Kind::Chat => &[
                "model",
                "messages",
                "stream",
                "stream_options",
                "temperature",
                "top_p",
                "n",
                "stop",
                "max_tokens",
                "max_completion_tokens",
                "presence_penalty",
                "frequency_penalty",
                "logit_bias",
                "logprobs",
                "top_logprobs",
                "seed",
                "response_format",
                "tools",
                "tool_choice",
                "parallel_tool_calls",
                "reasoning_effort",
                "prompt_cache_key",
                "user",
            ],
            Kind::Responses => &[
                "model",
                "input",
                "instructions",
                "stream",
                "temperature",
                "top_p",
                "max_output_tokens",
                "tools",
                "tool_choice",
                "parallel_tool_calls",
                "text",
                "reasoning",
                "truncation",
                "include",
                "store",
                "prompt_cache_key",
                "user",
            ],
            Kind::Embeddings => &["model", "input", "encoding_format", "dimensions", "user"],
            // the form's parts: `file` is the audio, the others short text fields
            Kind::Transcriptions => &[
                "model",
                "file",
                "language",
                "prompt",
                "response_format",
                "temperature",
                "timestamp_granularities[]",
            ],
            Kind::Speech => &["model", "input", "voice", "response_format", "speed"],
            Kind::Images => &[
                "model",
                "prompt",
                "n",
                "size",
                "response_format",
                "output_format",
                "seed",
                "user",
            ],
            // the form's parts: `image` (`image[]` for several) is a file, the others short text fields
            Kind::ImageEdits => &[
                "model",
                "prompt",
                "image",
                "image[]",
                "n",
                "size",
                "response_format",
                "output_format",
                "seed",
                "user",
            ],
        }
    }

    /// The API's path under `/v1`.
    pub fn path(self) -> &'static str {
        match self {
            Kind::Chat => "/chat/completions",
            Kind::Responses => "/responses",
            Kind::Embeddings => "/embeddings",
            Kind::Transcriptions => "/audio/transcriptions",
            Kind::Speech => "/audio/speech",
            Kind::Images => "/images/generations",
            Kind::ImageEdits => "/images/edits",
        }
    }

    /// The fields whose text the model reads: the prompt, for the estimate of its tokens. A transcription's audio is
    /// not a prompt; its `prompt` is, and the text a speech call speaks.
    pub fn prompt_fields(self) -> &'static [&'static str] {
        match self {
            Kind::Chat => &["messages", "tools"],
            Kind::Responses => &["input", "instructions", "tools"],
            Kind::Embeddings | Kind::Speech => &["input"],
            Kind::Transcriptions | Kind::Images | Kind::ImageEdits => &["prompt"],
        }
    }
}

/// The reasoning effort a request asks for (`reasoning_effort`, `reasoning.effort`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effort {
    /// No reasoning (`none`).
    Off,
    Low,
    Medium,
    High,
    Max,
}

impl Effort {
    /// An OpenAI effort given as `param`: `none`, `minimal` (low), `low`, `medium`, `high`, `xhigh` (max) or `max`;
    /// absent or null is none asked.
    ///
    /// # Errors
    ///
    /// 400 `invalid_value` for any other value, as OpenAI answers one.
    pub fn of(effort: Option<&Json>, param: &str) -> Result<Option<Effort>, ApiError> {
        let effort = match effort {
            None | Some(Json::Null) => return Ok(None),
            Some(effort) => effort,
        };
        Ok(Some(match effort.as_str() {
            Some("none") => Effort::Off,
            Some("minimal" | "low") => Effort::Low,
            Some("medium") => Effort::Medium,
            Some("high") => Effort::High,
            Some("xhigh" | "max") => Effort::Max,
            _ => {
                return Err(invalid(
                    Some(param),
                    "invalid_value",
                    &format!("{param} is none, minimal, low, medium, high, xhigh or max, not {effort}"),
                ))
            }
        }))
    }

    /// Whether a chat model thinks at this effort (Qwen3's `enable_thinking`): medium or more.
    pub fn thinks(self) -> bool {
        matches!(self, Effort::Medium | Effort::High | Effort::Max)
    }

    /// The reasoning level of this effort, as the conf's `<reasoning level>` and a catalog entry's `agent.reasoning`
    /// name it: `none`, `low`, `medium`, `high` or `max`.
    pub fn level(self) -> &'static str {
        match self {
            Effort::Off => "none",
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Max => "max",
        }
    }
}

/// A request's checked fields, its model not yet resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub kind: Kind,
    /// The model the request names (trimmed).
    pub model: String,
    pub stream: bool,
    /// The caller asked for the usage chunk of a Chat Completions stream.
    pub include_usage: bool,
    pub effort: Option<Effort>,
    /// The fields kept, without `model`, `stream` and `stream_options`.
    pub fields: Map<String, Json>,
    /// The characters of the prompt's text (the strings of its messages or input, its instructions, and its tools), with
    /// no inline image ([`string_chars`]).
    pub prompt_chars: usize,
    /// A transcription's audio.
    pub audio: Option<Audio>,
    /// The files of the images to edit.
    pub images: Vec<Vec<u8>>,
}

/// The output limit a request's fields ask for: the most of [`OUTPUT_LIMITS`] given.
pub fn asked_output(fields: &Map<String, Json>) -> Option<u64> {
    OUTPUT_LIMITS
        .iter()
        .filter_map(|key| fields.get(*key).and_then(Json::as_u64))
        .max()
}

/// The characters of the prompt that `value` gives: of its strings, and of a call's `arguments` given as an object the
/// JSON, as the prompt has it whole. An inline image or sound of a content part is not text: its tokens go by its size,
/// which the caller counts.
pub fn string_chars(value: &Json) -> usize {
    match value {
        Json::String(text) => text.chars().count(),
        Json::Array(items) => items.iter().map(string_chars).sum(),
        Json::Object(map) => {
            let is_sound = map.get("type").and_then(Json::as_str) == Some("input_audio");
            let is_image = matches!(
                map.get("type").and_then(Json::as_str),
                Some("image_url" | "input_image")
            );
            map.iter()
                .filter(|(key, value)| !(is_image && key.as_str() == "image_url" && inline_image(value).is_some()))
                // a sound's file, in base64
                .filter(|(key, _)| !(is_sound && key.as_str() == "input_audio"))
                .map(|(key, value)| match value {
                    Json::Object(_) | Json::Array(_) if key == "arguments" => value.to_string().chars().count(),
                    _ => string_chars(value),
                })
                .sum()
        }
        _ => 0,
    }
}

/// The `data:` URL of an inline image, the value of an `image_url`: a string (Responses) or an object's `url` (Chat
/// Completions).
pub fn inline_image(image_url: &Json) -> Option<&str> {
    image_url
        .as_str()
        .or_else(|| image_url.get("url")?.as_str())
        .filter(|url| {
            let start = url.trim_start().get(.."data:image/".len());
            start.is_some_and(|start| start.eq_ignore_ascii_case("data:image/"))
        })
}

fn invalid(param: Option<&str>, code: &str, message: &str) -> ApiError {
    ApiError::invalid(param, code, message)
}

/// Function tools only, each with a name: no tool runs where the model is.
fn check_tools(kind: Kind, tools: &Json) -> Result<(), ApiError> {
    let tools = tools
        .as_array()
        .ok_or_else(|| invalid(Some("tools"), "invalid_type", "tools must be a list"))?;
    for (at, tool) in tools.iter().enumerate() {
        let kind_of = tool.get("type").and_then(Json::as_str).unwrap_or_default();
        if kind_of != "function" {
            return Err(invalid(
                Some("tools"),
                "unsupported_tool",
                &format!(
                    "tools[{at}] is of type {kind_of:?}: only function tools are taken, passed to the model; no tool runs here"
                ),
            ));
        }
        let name = match kind {
            Kind::Chat => tool.pointer("/function/name"),
            _ => tool.get("name"),
        };
        if !name.and_then(Json::as_str).is_some_and(|name| !name.is_empty()) {
            return Err(invalid(
                Some("tools"),
                "invalid_value",
                &format!("tools[{at}] has no function name"),
            ));
        }
    }
    Ok(())
}

/// The characters of the prompt of a request of `kind`: the strings of its [`Kind::prompt_fields`], and a tool list's
/// JSON. [`crate::chat`]'s readers count them themselves, so no caller can pass a smaller count past the bound.
pub fn prompt_chars(kind: Kind, fields: &Map<String, Json>) -> usize {
    kind.prompt_fields()
        .iter()
        .filter_map(|key| Some((*key, fields.get(*key)?)))
        .map(|(key, value)| {
            if key == "tools" {
                value.to_string().len()
            } else {
                string_chars(value)
            }
        })
        .sum()
}

/// A request body as the JSON object every API takes.
///
/// # Errors
///
/// The 400 `invalid_json` of a body that is not JSON, or not an object.
pub fn parse_body(body: &[u8]) -> Result<Map<String, Json>, ApiError> {
    let body: Json = serde_json::from_slice(body)
        .map_err(|error| invalid(None, "invalid_json", &format!("the request body is not JSON: {error}")))?;
    match body {
        Json::Object(fields) => Ok(fields),
        _ => Err(invalid(None, "invalid_json", "the request body must be a JSON object")),
    }
}

/// The model a request names: a string that is not blank, trimmed.
pub(crate) fn model_in(fields: &Map<String, Json>) -> Result<String, ApiError> {
    match fields.get("model") {
        Some(Json::String(model)) if !model.trim().is_empty() => Ok(model.trim().to_string()),
        _ => Err(invalid(
            Some("model"),
            "missing_required_parameter",
            "model must name a model",
        )),
    }
}

/// The model a request names ([`model_in`]), taken out of its fields.
pub(crate) fn model_of(fields: &mut Map<String, Json>) -> Result<String, ApiError> {
    let model = model_in(fields)?;
    fields.remove("model");
    Ok(model)
}

/// Check a request body for `kind`: a JSON object of allowlisted fields with a `model` and the content the API needs,
/// one choice (`n` 1), and output limits that are whole numbers. A transcription is a form, never JSON
/// ([`crate::audio::read_transcription`]), and so is an image edit ([`crate::edits::read`]).
///
/// # Errors
///
/// The 400 naming what is wrong.
pub fn prepare(kind: Kind, body: &[u8]) -> Result<Request, ApiError> {
    let what = match kind {
        Kind::Transcriptions => "a transcription",
        Kind::ImageEdits => "an image edit",
        _ => return prepare_fields(kind, parse_body(body)?),
    };
    Err(invalid(
        None,
        "invalid_value",
        &format!("{what} is a multipart/form-data request"),
    ))
}

/// [`prepare`] of a request's fields.
pub(crate) fn prepare_fields(kind: Kind, mut fields: Map<String, Json>) -> Result<Request, ApiError> {
    if let Some(field) = fields.keys().find(|key| !kind.fields().contains(&key.as_str())) {
        let why = match field.as_str() {
            "previous_response_id" | "conversation" | "background" | "prompt" => {
                " (only store: false is taken, so there is no stored response or conversation to refer to)"
            }
            _ => "",
        };
        return Err(invalid(
            Some(field),
            "unsupported_parameter",
            &format!("{field} is not taken{why}"),
        ));
    }
    let model = model_of(&mut fields)?;
    let stream = match fields.remove("stream") {
        None | Some(Json::Null) => false,
        Some(Json::Bool(stream)) => stream,
        Some(_) => return Err(invalid(Some("stream"), "invalid_type", "stream must be true or false")),
    };
    if stream && matches!(kind, Kind::Embeddings | Kind::Images | Kind::ImageEdits) {
        let what = if kind == Kind::Embeddings {
            "embeddings"
        } else {
            "images"
        };
        return Err(invalid(
            Some("stream"),
            "unsupported_parameter",
            &format!("{what} do not stream"),
        ));
    }
    let mut include_usage = false;
    match fields.remove("stream_options") {
        None | Some(Json::Null) => {}
        Some(Json::Object(options)) => {
            if let Some(key) = options.keys().find(|key| *key != "include_usage") {
                return Err(invalid(
                    Some("stream_options"),
                    "unsupported_parameter",
                    &format!("stream_options.{key} is not taken"),
                ));
            }
            include_usage = options.get("include_usage").and_then(Json::as_bool).unwrap_or(false);
        }
        Some(_) => {
            return Err(invalid(
                Some("stream_options"),
                "invalid_type",
                "stream_options must be an object",
            ))
        }
    }
    if fields.get("n").is_some_and(|n| !n.is_null() && n.as_u64() != Some(1)) {
        return Err(invalid(
            Some("n"),
            "unsupported_value",
            "one choice only: n must be 1 (make more calls for more choices)",
        ));
    }
    for key in OUTPUT_LIMITS {
        if fields
            .get(key)
            .is_some_and(|limit| !limit.is_null() && !limit.as_u64().is_some_and(|limit| limit > 0))
        {
            return Err(invalid(
                Some(key),
                "invalid_value",
                &format!("{key} must be a whole number above 0"),
            ));
        }
    }
    match kind {
        Kind::Chat => {
            let messages = fields.get("messages").and_then(Json::as_array);
            if !messages.is_some_and(|messages| !messages.is_empty() && messages.iter().all(Json::is_object)) {
                return Err(invalid(
                    Some("messages"),
                    "invalid_value",
                    "messages must be a list of message objects with at least one",
                ));
            }
        }
        Kind::Responses => {
            if !fields
                .get("input")
                .is_some_and(|input| input.is_string() || input.is_array())
            {
                return Err(invalid(
                    Some("input"),
                    "invalid_value",
                    "input must be text or a list of items",
                ));
            }
            if fields.get("store").is_some_and(|store| store != &Json::Bool(false)) {
                return Err(invalid(Some("store"), "invalid_value", "only store: false is taken"));
            }
            if let Some(include) = fields.get("include") {
                let allowed = include.as_array().is_some_and(|items| {
                    items
                        .iter()
                        .all(|item| item.as_str() == Some("reasoning.encrypted_content"))
                });
                if !allowed {
                    return Err(invalid(
                        Some("include"),
                        "invalid_value",
                        "include may only list reasoning.encrypted_content",
                    ));
                }
            }
        }
        Kind::Embeddings => match fields.get("input") {
            Some(input) if input.is_string() || input.is_array() => crate::embeddings::check_count(input)?,
            _ => return Err(invalid(Some("input"), "invalid_value", "input must be text or a list")),
        },
        Kind::Speech => check_speech(&fields)?,
        Kind::Images | Kind::ImageEdits => crate::making::check_making(&fields)?,
        // a form of its own fields
        Kind::Transcriptions => {}
    }
    if let Some(tools) = fields.get("tools") {
        check_tools(kind, tools)?;
    }
    let effort = match kind {
        Kind::Chat => Effort::of(fields.get("reasoning_effort"), "reasoning_effort")?,
        Kind::Responses => Effort::of(
            fields.get("reasoning").and_then(|reasoning| reasoning.get("effort")),
            "reasoning.effort",
        )?,
        Kind::Embeddings | Kind::Transcriptions | Kind::Speech | Kind::Images | Kind::ImageEdits => None,
    };
    let prompt_chars = prompt_chars(kind, &fields);
    Ok(Request {
        kind,
        model,
        stream,
        include_usage,
        effort,
        fields,
        prompt_chars,
        audio: None,
        images: Vec::new(),
    })
}

/// The output limit fields of `fields` set to `limit`, as the API's own field (`max_tokens` for Chat Completions,
/// `max_output_tokens` for Responses), the others removed.
pub fn set_output_limit(kind: Kind, fields: &mut Map<String, Json>, limit: u64) {
    for key in OUTPUT_LIMITS {
        fields.remove(key);
    }
    let key = if kind == Kind::Chat {
        "max_tokens"
    } else {
        "max_output_tokens"
    };
    fields.insert(key.to_string(), json!(limit));
}

#[cfg(test)]
#[path = "request_tests.rs"]
mod tests;
