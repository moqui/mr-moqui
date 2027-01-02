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

//! The model providers (plan 4.2): a provider-neutral [`ModelRequest`], the [`Protocol`] trait with one implementation
//! per wire protocol ([`chat_completions`], [`responses`], [`anthropic`], the scripted [`fake`] and the built-in engine's
//! [`local`]), the normalized
//! [`ProviderEvent`]s every protocol decodes to, and [`call`], which sends a request and assembles the [`Reply`].
//!
//! A call goes through [`moqui_core::outbound::open`] (so a test's installed `HttpSender` answers it), and its body is read
//! by the reader-thread [`pump`] and the [`sse`] parser. A retryable error is tried again up to
//! [`classify::MAX_ATTEMPTS`] times; a reply cut at the output limit with no complete tool call is asked again once
//! with twice the output; an empty reply gets one nudge when the caller gives one; a context overflow goes to the
//! caller's compaction hook once. Each attempt is an `LlmCall` row ([`super::usage`]). Provider calls are the one
//! outbound path a sim allows: nothing here checks the sim.
//!
//! The reasoning level of a request is a JSON patch per model, deep-merged onto the body after the model's api-config
//! (nested objects combine, scalars and arrays replace, null removes a key), as Java's `LlmApiConfig`; a patch cannot
//! replace the messages, the input, the instructions, the system prompt, the tools or `stream`. What a model gives back
//! to be replayed (Anthropic thinking signatures, Responses reasoning items, Gemini thought signatures, DeepSeek
//! `reasoning_content`) is the [`ReplayBag`] of its assistant message, sent back only to the same endpoint and model,
//! and only as the model's `reasoning-replay` says.

pub mod anthropic;
pub mod chat_completions;
pub mod classify;
pub mod fake;
pub mod local;
pub mod pump;
pub mod reported;
pub mod responses;
pub mod sse;

#[cfg(test)]
mod declined_tests;
#[cfg(test)]
mod note_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod remote_helper_tests;

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::error::Error;
use moqui_lib::sync::{lock, wait_timeout};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as Json};

use super::conf::{EndpointConf, ProtocolId, ReasoningLevel, ReasoningReplay};
use super::images::send::{self, Picture, Pictures, Sight};
use super::images::tokens::ImageRule;
use super::images::ImageRef;
use super::registry::Target;
use super::usage::{self, CallRecord, CallSource, Usage};
use super::LlmFacade;
use moqui_core::entity::EntityFacade;
use moqui_core::outbound::OpenResponse;

pub use classify::{ErrorClass, Finish, ProviderError};
pub use pump::CancelToken;

/// The largest error body read.
pub(crate) const MAX_ERROR_BODY: usize = 1024 * 1024;

/// The largest whole JSON body read, when a server answers without streaming.
pub(crate) const MAX_JSON_BODY: usize = 16 * 1024 * 1024;

/// The most bytes read of one attempt's stream, events and their framing together: far more than a model's longest output.
const MAX_STREAM: usize = 64 * 1024 * 1024;

/// The limit of a call that has no deadline: the pump's idle limit ends a silent one long before.
const DEFAULT_CALL_LIMIT: Duration = Duration::from_secs(30 * 60);

/// A tool the model may call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// A JSON schema object; `null` is an object with no properties.
    pub parameters: Json,
}

impl ToolSpec {
    pub fn new(name: impl Into<String>, description: impl Into<String>, parameters: Json) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            parameters,
        }
    }

    /// The parameters schema, `{"type":"object","properties":{}}` when none was given.
    pub fn schema(&self) -> Json {
        match &self.parameters {
            Json::Null => json!({"type": "object", "properties": {}}),
            schema => schema.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
    /// The result of a tool call.
    Tool,
}

/// A complete tool call: its arguments are a JSON object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Json,
}

/// One message of the history.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub text: String,
    /// An assistant message's tool calls.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    /// A tool result's call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    /// A tool result that is an error.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_error: bool,
    /// What an assistant message gives back to its model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay: Option<ReplayBag>,
    /// The model's own text of a JSON tool mode reply (plan 7.9), sent in place of the text and calls to a model in
    /// that mode, so its next request starts with the bytes it wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
    /// A user message of the server's, not the user's (the conversation's mode, [`crate::run::mode_note`]): it starts no
    /// turn and takes no tail.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub note: bool,
    /// A user message's or a tool result's images ([`crate::images`]): where they are stored, never their bytes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageRef>,
    /// The bytes at the end of a tool result's text that are the server's own words: the tools of the screen it came to
    /// ([`crate::run::screen_note`]).
    #[serde(default, skip_serializing_if = "is_none_told")]
    pub told: usize,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // as serde calls it
fn is_none_told(told: &usize) -> bool {
    *told == 0
}

impl Message {
    fn new(role: Role, text: impl Into<String>) -> Self {
        Self {
            role,
            text: text.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
            is_error: false,
            replay: None,
            raw: None,
            note: false,
            images: Vec::new(),
            told: 0,
        }
    }

    pub fn user(text: impl Into<String>) -> Self {
        Self::new(Role::User, text)
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self::new(Role::Assistant, text)
    }

    pub fn tool_result(call_id: impl Into<String>, name: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            tool_call_id: Some(call_id.into()),
            tool_name: Some(name.into()),
            ..Self::new(Role::Tool, text)
        }
    }
}

/// Put a note ([`Message::note`]) at the end of the user message before it, when there is one: many a chat template
/// refuses two user messages in a row. After a tool result it is a message of its own. `messages` are a chat's, as sent.
pub(crate) fn join_note(messages: &mut [Json], note: &str) -> bool {
    let Some(last) = messages.last_mut().filter(|last| last["role"] == "user") else {
        return false;
    };
    match &mut last["content"] {
        Json::String(text) => text.push_str(&format!("\n\n{note}")),
        Json::Array(parts) => parts.push(json!({"type": "text", "text": note})),
        _ => return false,
    }
    true
}

/// What a model gave back with an assistant message to be sent back on later requests, tied to the endpoint and model
/// that made it: signatures and encrypted reasoning are rejected (or worse, misread) anywhere else.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReplayBag {
    pub endpoint_id: String,
    pub model_id: String,
    pub items: Vec<ReplayItem>,
}

impl ReplayBag {
    /// Whether this bag goes back to `target`.
    pub fn is_for(&self, target: &Target) -> bool {
        self.endpoint_id == target.endpoint.id && self.model_id == target.model.id
    }

    /// The JSON text an assistant message stores.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// # Errors
    ///
    /// Returns an error when the text is not a stored bag.
    pub fn from_json(text: &str) -> Result<Self, Error> {
        serde_json::from_str(text).map_err(|error| Error::new(format!("a stored replay bag does not read: {error}")))
    }
}

/// One thing to replay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ReplayItem {
    /// An Anthropic `thinking` block; its text may be empty (thinking omitted), the signature carries it.
    Thinking {
        thinking: String,
        signature: String,
    },
    RedactedThinking {
        data: String,
    },
    /// A Responses `reasoning` output item with its `encrypted_content`.
    ResponsesReasoning {
        item: Json,
    },
    /// Chat Completions `reasoning_content`, echoed on the next request (DeepSeek's thinking mode requires it on tool
    /// turns, even empty).
    ReasoningContent {
        text: String,
    },
    /// The fields of a Chat Completions tool call beyond id, type and function: Gemini's
    /// `extra_content.google.thought_signature`.
    ToolCallExtra {
        call_id: String,
        fields: Map<String, Json>,
    },
    /// The fields of a Chat Completions assistant message beyond its content and calls (`extra_content`).
    MessageExtra {
        fields: Map<String, Json>,
    },
    /// The fake protocol's.
    Fake {
        token: String,
    },
}

/// A JSON schema the reply must follow (structured output).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResponseSchema {
    pub name: String,
    pub schema: Json,
    pub strict: bool,
}

/// A provider-neutral request: the stable system blocks, the tools (sent sorted by name), the append-only history, the
/// volatile tail of the newest user message, a reasoning level (else the target's), an output limit (else the
/// model's), an optional response schema and a cache key (the conversation id).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelRequest {
    pub system: Vec<String>,
    pub tools: Vec<ToolSpec>,
    pub history: Vec<Message>,
    /// Sent after the text of the newest user message. The caller keeps the same tail for the later steps of a turn, so
    /// the message's bytes do not change (append-only).
    pub tail: Option<String>,
    pub reasoning: Option<ReasoningLevel>,
    pub max_output: Option<u32>,
    pub response_schema: Option<ResponseSchema>,
    pub cache_key: Option<String>,
    /// The bytes of the history's images as this request's target gets them ([`send::resolve`]); [`call`] reads them.
    /// Without them no image is sent, and each message's text says so.
    pub pictures: Option<Pictures>,
    /// Sounds that go with this one request and are kept nowhere ([`crate::tools::documents`]).
    pub sounds: Vec<Sound>,
}

/// A sound beside a tool's result, for a model that hears ([`Target::hears`]).
#[derive(Clone, PartialEq)]
pub struct Sound {
    /// The call whose result it goes with.
    pub tool_call_id: String,
    /// The line it stands under: what it is.
    pub line: String,
    /// How many of that result's images come before it.
    pub after: usize,
    /// Its file (WAV), as a `data:` URL.
    pub url: Arc<str>,
    /// Its file's bytes.
    pub size: usize,
}

impl Sound {
    /// The tokens of one second, about: of the one family of models here that hears, with the tokens around each.
    const TOKENS_A_SECOND: u64 = 11;
    /// The bytes of a second of 16 kHz samples.
    const SECOND: u64 = 32_000;

    pub fn new(tool_call_id: &str, line: String, after: usize, wav: &[u8]) -> Self {
        Self {
            tool_call_id: tool_call_id.to_string(),
            line,
            after,
            url: send::Picture::new("audio/wav", wav).data_url().into(),
            size: wav.len(),
        }
    }

    pub fn tokens(&self) -> u64 {
        // its line, of about 3 characters a token
        (self.size as u64).div_ceil(Self::SECOND) * Self::TOKENS_A_SECOND + self.line.len() as u64 / 3
    }
}

impl std::fmt::Debug for Sound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sound({} bytes, of {})", self.size, self.tool_call_id)
    }
}

impl ModelRequest {
    /// The sounds that go with message `index`, in order.
    pub fn sounds_of(&self, index: usize) -> impl Iterator<Item = &Sound> {
        let id = self.history[index].tool_call_id.as_deref();
        self.sounds
            .iter()
            .filter(move |sound| Some(sound.tool_call_id.as_str()) == id)
    }

    /// The system blocks as one text.
    pub fn system_text(&self) -> String {
        self.system
            .iter()
            .map(String::as_str)
            .filter(|block| !block.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// The tools sorted by name.
    pub fn sorted_tools(&self) -> Vec<&ToolSpec> {
        let mut tools: Vec<&ToolSpec> = self.tools.iter().collect();
        tools.sort_by(|left, right| left.name.cmp(&right.name));
        tools
    }

    pub fn level(&self, target: &Target) -> ReasoningLevel {
        self.reasoning.unwrap_or(target.reasoning)
    }

    /// The output limit: the request's, else the model's.
    pub fn max_output(&self, target: &Target) -> Option<u32> {
        self.max_output.or(target.model.max_output)
    }

    /// The text of message `index` as sent: a line naming each of its images, its text, and the tail when it is the
    /// newest user message. The images themselves ([`Self::pictures_of`]) go before it.
    pub fn text_of(&self, index: usize) -> Cow<'_, str> {
        let text = self.text_without_images(index);
        let images = &self.history[index].images;
        if images.is_empty() {
            return text;
        }
        let mut lines: Vec<String> = images
            .iter()
            .map(|image| send::line(image, self.sight(image)))
            .collect();
        if !text.is_empty() {
            lines.push(String::new());
            lines.push(text.into_owned());
        }
        Cow::Owned(lines.join("\n"))
    }

    fn sight(&self, image: &ImageRef) -> Sight<'_> {
        self.pictures
            .as_ref()
            .map_or(Sight::Blind { may_turn_on: true }, |pictures| pictures.sight(image))
    }

    /// The images of message `index` the target is shown, in order.
    pub fn pictures_of(&self, index: usize) -> Vec<(&ImageRef, &Picture)> {
        self.history[index]
            .images
            .iter()
            .filter_map(|image| match self.sight(image) {
                Sight::Shown(picture) => Some((image, picture.as_ref())),
                _ => None,
            })
            .collect()
    }

    /// The text of message `index`, with the tail when it is the newest user message, and no line of its images.
    pub fn text_without_images(&self, index: usize) -> Cow<'_, str> {
        let message = &self.history[index];
        match &self.tail {
            Some(tail) if message.role == Role::User && Some(index) == self.newest_user() && !tail.is_empty() => {
                Cow::Owned(if message.text.is_empty() {
                    tail.clone()
                } else {
                    format!("{}\n\n{tail}", message.text)
                })
            }
            _ => Cow::Borrowed(&message.text),
        }
    }

    fn newest_user(&self) -> Option<usize> {
        self.history
            .iter()
            .rposition(|message| message.role == Role::User && !message.note)
    }

    /// The replay bag each message sends to `target`: only an assistant message's, only one made by the same endpoint
    /// and model, and per the model's `reasoning-replay`: none, those of the turn in progress (after the newest user
    /// message), or all.
    pub fn replays<'a>(&'a self, target: &Target) -> Vec<Option<&'a ReplayBag>> {
        let from = match target.model.behavior.reasoning_replay {
            ReasoningReplay::None => usize::MAX,
            ReasoningReplay::Last => self.newest_user().map_or(0, |index| index + 1),
            ReasoningReplay::All => 0,
        };
        self.history
            .iter()
            .enumerate()
            .map(|(index, message)| {
                message
                    .replay
                    .as_ref()
                    .filter(|bag| index >= from && message.role == Role::Assistant && bag.is_for(target))
            })
            .collect()
    }
}

/// A normalized event of a model's stream. Tool events carry the call's index within the reply.
#[derive(Clone, Debug, PartialEq)]
pub enum ProviderEvent {
    Started {
        model: Option<String>,
        id: Option<String>,
    },
    Text {
        index: u32,
        delta: String,
    },
    Reasoning {
        delta: String,
    },
    Replay(ReplayItem),
    ToolStart {
        index: u32,
        call_id: String,
        name: String,
    },
    ToolArgs {
        index: u32,
        delta: String,
    },
    ToolEnd {
        index: u32,
    },
    Usage(Usage),
    /// The usage reported is an estimate (the built-in engine's chat that its caller stopped and its script did not
    /// answer).
    UsageEstimated,
    /// Why the model declined, where its provider says so (Claude's `stop_details`).
    Declined(Declined),
    Finish(Finish),
}

/// Why a model declined: the provider's category (`cyber`, `bio` ...) and its words, each when given.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Declined {
    pub category: Option<String>,
    pub explanation: Option<String>,
}

impl ProviderEvent {
    /// The event as JSON, for the golden files and the content log.
    pub fn to_json(&self) -> Json {
        match self {
            ProviderEvent::Started { model, id } => json!({"type": "started", "model": model, "id": id}),
            ProviderEvent::Text { index, delta } => json!({"type": "text", "index": index, "delta": delta}),
            ProviderEvent::Reasoning { delta } => json!({"type": "reasoning", "delta": delta}),
            ProviderEvent::Replay(item) => json!({"type": "replay", "item": item}),
            ProviderEvent::ToolStart { index, call_id, name } => {
                json!({"type": "tool_start", "index": index, "call_id": call_id, "name": name})
            }
            ProviderEvent::ToolArgs { index, delta } => json!({"type": "tool_args", "index": index, "delta": delta}),
            ProviderEvent::ToolEnd { index } => json!({"type": "tool_end", "index": index}),
            ProviderEvent::Usage(usage) => {
                let mut event = json!({
                    "type": "usage",
                    "input": usage.input,
                    "cached_input": usage.cached_input,
                    "cache_write": usage.cache_write,
                    "output": usage.output,
                    "reasoning": usage.reasoning,
                });
                // only Anthropic's 1-hour cache and OpenAI's 12-hour one have them
                if usage.cache_write_1h > 0 {
                    event["cache_write_1h"] = json!(usage.cache_write_1h);
                }
                if usage.cache_write_12h > 0 {
                    event["cache_write_12h"] = json!(usage.cache_write_12h);
                }
                event
            }
            ProviderEvent::UsageEstimated => json!({"type": "usage_estimated"}),
            ProviderEvent::Declined(why) => {
                json!({"type": "declined", "category": why.category, "explanation": why.explanation})
            }
            ProviderEvent::Finish(finish) => match finish.error() {
                Some(error) => json!({
                    "type": "finish",
                    "finish": finish.as_str(),
                    "class": error.class.as_str(),
                    "status": error.status,
                    "code": error.code,
                    "message": error.message,
                }),
                None => json!({"type": "finish", "finish": finish.as_str()}),
            },
        }
    }
}

/// An encoded request: where it goes, its headers and its JSON body.
#[derive(Clone, Debug, PartialEq)]
pub struct HttpCall {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Json,
}

/// A wire protocol.
pub trait Protocol: Send + Sync {
    /// `chat-completions`, `responses`, `anthropic-messages`, `fake` or `local`.
    fn id(&self) -> &'static str;

    /// The request for `target`.
    ///
    /// # Errors
    ///
    /// Returns an error when the request cannot be sent to this protocol.
    fn encode(&self, request: &ModelRequest, target: &Target) -> Result<HttpCall, Error>;

    /// A decoder for one call, stateful over its stream.
    fn decoder(&self) -> Box<dyn Decoder>;

    /// The error of a response that did not succeed.
    fn classify(&self, status: u16, headers: &[(String, String)], body: &str) -> ProviderError {
        classify::classify_http(status, headers, body)
    }

    /// Send the call and return once the response headers are in. Once `abort` is set the request's connection is
    /// closed, before the headers or in the body, so the server stops working on it. The fake and the built-in engine
    /// answer in this process.
    ///
    /// # Errors
    ///
    /// Returns an error when the request fails before the response headers, or `abort` was set first.
    fn open(
        &self,
        call: &HttpCall,
        target: &Target,
        timeout: Duration,
        abort: &pump::Abort,
    ) -> Result<OpenResponse, Error> {
        open_http(call, target, timeout, abort)
    }
}

/// Turns the frames of one stream into events.
pub trait Decoder: Send {
    fn frame(&mut self, frame: &sse::Frame, out: &mut Vec<ProviderEvent>);

    /// The stream ended (`[DONE]` or the end of the body): the closing events, and a finish when the stream sent none.
    fn end(&mut self, out: &mut Vec<ProviderEvent>);

    /// A whole JSON body, from a server that answered without streaming.
    fn body(&mut self, body: &Json, out: &mut Vec<ProviderEvent>);
}

/// The implementation of a protocol.
pub fn protocol(id: ProtocolId) -> &'static dyn Protocol {
    match id {
        ProtocolId::ChatCompletions => &chat_completions::ChatCompletions,
        ProtocolId::Responses => &responses::Responses,
        ProtocolId::AnthropicMessages => &anthropic::AnthropicMessages,
        ProtocolId::Fake => &fake::Fake,
        ProtocolId::Local => &local::Local,
    }
}

/// The headers of an HTTP protocol: JSON in, a stream out, the auth header and the endpoint's own headers.
pub(crate) fn http_headers(target: &Target) -> Vec<(String, String)> {
    let mut headers = vec![
        ("Content-Type".to_string(), "application/json".to_string()),
        ("Accept".to_string(), "text/event-stream".to_string()),
    ];
    if let Some(auth) = target.endpoint.auth() {
        headers.push(auth);
    }
    for (name, value) in &target.endpoint.headers {
        headers.retain(|(known, _)| !known.eq_ignore_ascii_case(name));
        headers.push((name.clone(), value.clone()));
    }
    headers
}

fn open_http(call: &HttpCall, target: &Target, timeout: Duration, abort: &pump::Abort) -> Result<OpenResponse, Error> {
    let body = serde_json::to_vec(&call.body).map_err(|error| Error::new(format!("the request body: {error}")))?;
    let request = post_request(
        &target.endpoint,
        call.url.clone(),
        call.headers.clone(),
        bytes::Bytes::from(body),
        timeout,
    );
    let certificate = target.endpoint.helper_certificate.as_deref();
    open_endpoint(request, certificate, target.endpoint.direct, abort)
}

/// Open `request` with this server's outbound client; one of a managed helper (`certificate`) or with `direct`
/// ([`EndpointConf::direct`]) with a client that uses no proxy, follows no redirect and reaches no link-local address, and
/// with `direct` none outside this organization's network either.
fn open_endpoint(
    request: moqui_core::outbound::OpenRequest,
    certificate: Option<&str>,
    direct: bool,
    abort: &pump::Abort,
) -> Result<OpenResponse, Error> {
    if certificate.is_none() && !direct {
        return moqui_core::outbound::open_with_abort(request, Some(abort));
    }
    use moqui_lib::http;
    let mut client = http::RestClient::new()
        .no_proxy(true)
        .deny_link_local_addresses(true)
        .redirects(0, false)
        .connect_timeout(request.connect_timeout.unwrap_or(Duration::from_secs(10)));
    if direct {
        client = client.only_inside_addresses();
    }
    if let Some(cert) = certificate {
        client = client.https_only(true).only_root_certificates_pem(cert.as_bytes());
    }
    let response = client.open_abortable(
        http::OpenRequest {
            method: http::Method::Post,
            url: request.url,
            headers: request.headers,
            body: request.body,
            timeout: request.timeout,
        },
        abort,
    )?;
    Ok(OpenResponse {
        status: response.status,
        headers: response.headers,
        length: response.length,
        reader: response.reader,
    })
}

/// A POST of `body` to `endpoint`'s `url`: the call has `timeout` in all, and its connection the endpoint's
/// `connect-timeout-seconds` to open.
fn post_request(
    endpoint: &EndpointConf,
    url: String,
    headers: Vec<(String, String)>,
    body: bytes::Bytes,
    timeout: Duration,
) -> moqui_core::outbound::OpenRequest {
    moqui_core::outbound::OpenRequest {
        method: moqui_core::outbound::Method::Post,
        url,
        headers,
        body: Some(body),
        timeout: Some(timeout),
        follow_redirects: false,
        // a model endpoint is the configuration's, often on this machine (a local model server)
        deny_internal: false,
        connect_timeout: Some(endpoint.connect_duration()),
    }
}

/// The keys of a body a patch cannot change.
const PROTECTED_KEYS: [&str; 6] = ["messages", "input", "instructions", "system", "tools", "stream"];

/// Merge `patch` onto `dest`: nested objects combine, other values replace, null removes the key.
pub fn deep_merge(dest: &mut Map<String, Json>, patch: &Map<String, Json>) {
    for (key, value) in patch {
        match value {
            Json::Null => {
                dest.remove(key);
            }
            Json::Object(nested) => {
                let slot = dest.entry(key.clone()).or_insert_with(|| Json::Object(Map::new()));
                if !slot.is_object() {
                    *slot = Json::Object(Map::new());
                }
                if let Json::Object(slot) = slot {
                    deep_merge(slot, nested);
                }
            }
            other => {
                dest.insert(key.clone(), other.clone());
            }
        }
    }
}

/// The model's api-config and then its patch for `level`, merged onto `body`, leaving the protected keys as the
/// protocol wrote them.
pub fn apply_patches(body: &mut Json, target: &Target, level: ReasoningLevel) {
    apply_model_patches(body, target, Some(level));
}

/// [`apply_patches`] with the level's patch only when there is a level (the gateway applies one only when the request
/// or the alias's feature asks for it).
pub fn apply_model_patches(body: &mut Json, target: &Target, level: Option<ReasoningLevel>) {
    let Json::Object(map) = body else {
        return;
    };
    let kept: Vec<(&str, Option<Json>)> = PROTECTED_KEYS
        .iter()
        .map(|key| (*key, map.get(*key).cloned()))
        .collect();
    for patch in [
        target.model.api_config.as_ref(),
        level.and_then(|level| target.model.reasoning.get(&level)),
    ]
    .into_iter()
    .flatten()
    {
        if let Json::Object(patch) = patch {
            deep_merge(map, patch);
        }
    }
    for (key, value) in kept {
        match value {
            Some(value) => {
                map.insert(key.to_string(), value);
            }
            None => {
                map.remove(key);
            }
        }
    }
}

/// Tool arguments as a JSON object, parsed leniently and then strictly: empty is `{}`; code fences, trailing commas and
/// Python's `True`, `False` and `None` are repaired, a string holding the object is unwrapped, single quotes become
/// double when there are no double quotes; what is left must parse as an object. A cut argument string is not
/// completed.
///
/// # Errors
///
/// Returns why the arguments are not an object.
pub fn parse_arguments(raw: &str) -> Result<Json, String> {
    let text = raw.trim().trim_start_matches('\u{feff}');
    if text.is_empty() {
        return Ok(Json::Object(Map::new()));
    }
    let object = |value: Json| -> Result<Json, String> {
        match value {
            Json::Object(_) => Ok(value),
            Json::String(inner) => match serde_json::from_str::<Json>(&inner) {
                Ok(value @ Json::Object(_)) => Ok(value),
                _ => Err("the arguments are a string, not a JSON object".to_string()),
            },
            other => Err(format!("the arguments are {}, not a JSON object", kind_of(&other))),
        }
    };
    if let Ok(value) = serde_json::from_str::<Json>(text) {
        return object(value);
    }
    let mut repaired = text.to_string();
    if repaired.starts_with("```") {
        repaired = repaired.trim_start_matches('`').to_string();
        if let Some(rest) = repaired.strip_prefix("json") {
            repaired = rest.to_string();
        }
        repaired = repaired.trim_end().trim_end_matches('`').trim().to_string();
    }
    if !repaired.contains('"') && repaired.contains('\'') {
        repaired = repaired.replace('\'', "\"");
    }
    repaired = repair_outside_strings(&repaired);
    match serde_json::from_str::<Json>(&repaired) {
        Ok(value) => object(value),
        Err(error) => Err(format!("the arguments are not JSON: {error}")),
    }
}

fn kind_of(value: &Json) -> &'static str {
    match value {
        Json::Null => "null",
        Json::Bool(_) => "a boolean",
        Json::Number(_) => "a number",
        Json::String(_) => "a string",
        Json::Array(_) => "an array",
        Json::Object(_) => "an object",
    }
}

/// Drop trailing commas and turn Python literals into JSON ones, outside string literals.
fn repair_outside_strings(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if in_string {
            out.push(ch);
            if ch == '\\' && index + 1 < chars.len() {
                out.push(chars[index + 1]);
                index += 1;
            } else if ch == '"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                out.push(ch);
            }
            ',' => {
                let next = chars[index + 1..].iter().find(|next| !next.is_whitespace());
                if !matches!(next, Some('}' | ']')) {
                    out.push(ch);
                }
            }
            _ if ch.is_ascii_alphabetic() && (index == 0 || !chars[index - 1].is_ascii_alphanumeric()) => {
                let word: String = chars[index..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
                    .collect();
                out.push_str(match word.as_str() {
                    "True" => "true",
                    "False" => "false",
                    "None" => "null",
                    other => other,
                });
                index += word.chars().count();
                continue;
            }
            _ => out.push(ch),
        }
        index += 1;
    }
    out
}

/// A tool call whose arguments did not parse: the run tells the model what was wrong.
#[derive(Clone, Debug, PartialEq)]
pub struct BadToolCall {
    pub id: String,
    pub name: String,
    pub raw_arguments: String,
    pub error: String,
}

/// What a call produced.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub model: Option<String>,
    pub response_id: Option<String>,
    pub text: String,
    pub reasoning: String,
    /// The complete calls, in order.
    pub tool_calls: Vec<ToolCall>,
    pub bad_tool_calls: Vec<BadToolCall>,
    /// The calls a cut at the output limit left incomplete, dropped.
    pub cut_tool_calls: usize,
    pub replay: Option<ReplayBag>,
    /// All attempts together.
    pub usage: Usage,
    /// The last attempt's usage was an estimate ([`ProviderEvent::UsageEstimated`]).
    pub usage_estimated: bool,
    /// The cost of all attempts, when the model has prices.
    pub cost: Option<Decimal>,
    pub finish: Finish,
    /// Why it declined ([`Finish::Refusal`]), where its provider says so.
    pub declined: Option<Declined>,
    /// HTTP attempts made, retries, nudges and re-asks included.
    pub attempts: u32,
    pub http_status: Option<u16>,
    /// The `LlmCall` rows, one per attempt.
    pub call_ids: Vec<String>,
    /// The text deltas of the last attempt.
    pub text_deltas: u32,
    pub first_token_ms: Option<i64>,
    pub nudged: bool,
}

impl Reply {
    /// A reply of nothing yet, that ended as it began: for a call's start, and the tests.
    pub(crate) fn empty() -> Self {
        Self {
            model: None,
            response_id: None,
            text: String::new(),
            reasoning: String::new(),
            tool_calls: Vec::new(),
            bad_tool_calls: Vec::new(),
            cut_tool_calls: 0,
            replay: None,
            usage: Usage::default(),
            usage_estimated: false,
            cost: None,
            finish: Finish::Empty,
            declined: None,
            attempts: 0,
            http_status: None,
            call_ids: Vec::new(),
            text_deltas: 0,
            first_token_ms: None,
            nudged: false,
        }
    }

    /// The assistant message to append to the history.
    pub fn assistant_message(&self) -> Message {
        Message {
            tool_calls: self.tool_calls.clone(),
            replay: self.replay.clone(),
            ..Message::assistant(self.text.clone())
        }
    }
}

/// Builds a [`Reply`] from the events of one attempt.
#[derive(Debug, Default)]
pub struct Assembler {
    model: Option<String>,
    response_id: Option<String>,
    text: String,
    reasoning: String,
    tools: BTreeMap<u32, (String, String, String)>,
    replay: Vec<ReplayItem>,
    usage: Usage,
    usage_estimated: bool,
    declined: Option<Declined>,
    finish: Option<Finish>,
    text_deltas: u32,
}

impl Assembler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, event: &ProviderEvent) {
        match event {
            ProviderEvent::Started { model, id } => {
                if model.is_some() {
                    self.model.clone_from(model);
                }
                if id.is_some() {
                    self.response_id.clone_from(id);
                }
            }
            ProviderEvent::Text { delta, .. } => {
                self.text.push_str(delta);
                self.text_deltas += 1;
            }
            ProviderEvent::Reasoning { delta } => self.reasoning.push_str(delta),
            ProviderEvent::Replay(item) => self.replay.push(item.clone()),
            ProviderEvent::ToolStart { index, call_id, name } => {
                let entry = self.tools.entry(*index).or_default();
                if !call_id.is_empty() {
                    entry.0.clone_from(call_id);
                }
                if !name.is_empty() {
                    entry.1.clone_from(name);
                }
            }
            ProviderEvent::ToolArgs { index, delta } => self.tools.entry(*index).or_default().2.push_str(delta),
            ProviderEvent::ToolEnd { .. } => {}
            ProviderEvent::Usage(usage) => self.usage = *usage,
            ProviderEvent::UsageEstimated => self.usage_estimated = true,
            ProviderEvent::Declined(why) => self.declined = Some(why.clone()),
            ProviderEvent::Finish(finish) => self.finish = Some(finish.clone()),
        }
    }

    pub fn has_finish(&self) -> bool {
        self.finish.is_some()
    }

    /// The reply, its tool arguments parsed: on a cut at the output limit only the calls whose arguments parse as they
    /// are stay, the rest are dropped; otherwise a call whose arguments do not parse even leniently is a bad call.
    pub fn finish(self, target: &Target) -> Reply {
        let finish = self.finish.unwrap_or_else(|| {
            Finish::Error(ProviderError::new(
                ErrorClass::Network,
                "the stream ended before the model finished",
            ))
        });
        let cut = finish == Finish::Length;
        let mut reply = Reply::empty();
        for (index, (id, name, raw)) in self.tools {
            let id = if id.is_empty() { format!("call_{index}") } else { id };
            let parsed = if cut {
                match serde_json::from_str::<Json>(raw.trim()) {
                    Ok(value @ Json::Object(_)) => Ok(value),
                    _ => {
                        reply.cut_tool_calls += 1;
                        continue;
                    }
                }
            } else {
                parse_arguments(&raw)
            };
            match parsed {
                Ok(arguments) if !name.is_empty() => reply.tool_calls.push(ToolCall { id, name, arguments }),
                Ok(_) => reply.bad_tool_calls.push(BadToolCall {
                    id,
                    name,
                    raw_arguments: raw,
                    error: "the call has no tool name".to_string(),
                }),
                Err(error) => reply.bad_tool_calls.push(BadToolCall {
                    id,
                    name,
                    raw_arguments: raw,
                    error,
                }),
            }
        }
        let complete = reply.tool_calls.len() + reply.bad_tool_calls.len();
        reply.finish = classify::settle(finish, !self.text.trim().is_empty(), complete);
        reply.model = self.model;
        reply.response_id = self.response_id;
        reply.text = self.text;
        reply.reasoning = self.reasoning;
        reply.usage = self.usage;
        reply.usage_estimated = self.usage_estimated;
        reply.declined = self.declined;
        reply.text_deltas = self.text_deltas;
        if !self.replay.is_empty() {
            reply.replay = Some(ReplayBag {
                endpoint_id: target.endpoint.id.clone(),
                model_id: target.model.id.clone(),
                items: self.replay,
            });
        }
        reply
    }
}

/// What a caller hears while a call streams.
#[derive(Debug)]
pub enum Signal<'a> {
    Event(&'a ProviderEvent),
    /// The call starts again (a retry, a nudge or a re-ask): text streamed so far is void.
    Restart {
        attempt: u32,
        reason: &'a str,
    },
}

/// Where the `LlmCall` rows go.
pub struct Recorder<'a> {
    pub llm: &'a LlmFacade,
    pub facade: &'a EntityFacade,
}

/// The caller's compaction of a request over the context window: a smaller request, or `None` to give up.
pub type CompactHook<'a> = &'a mut dyn FnMut(&ModelRequest) -> Option<ModelRequest>;

/// The caller's lend of its script engine for a step that may run a nested script ([`CallOptions::lend`]): it runs the
/// step it is given, with the engine lent.
pub type LendHook<'a> = &'a mut dyn FnMut(&mut dyn FnMut());

/// What a call may use of a budget, all its attempts together.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Room {
    pub tokens: Option<u64>,
    pub cost: Option<rust_decimal::Decimal>,
}

/// The least output an attempt is made for.
const LEAST_OUTPUT: u64 = 256;

impl Room {
    /// The output an attempt of `request` may have with `spent` of the room gone: `None` when its prompt, or the least
    /// output after it, does not fit.
    fn output(&self, target: &Target, input: &Usage, output: u64, spent: &Usage) -> Option<u64> {
        let mut output = output;
        if let Some(tokens) = self.tokens {
            let left = tokens
                .saturating_sub(spent.input + spent.output)
                .saturating_sub(input.input);
            output = output.min(left);
        }
        if let (Some(cost), Some(before)) = (self.cost, usage::cost(&target.model.prices, spent)) {
            let prompt = usage::cost(&target.model.prices, input).unwrap_or_default();
            let left = cost - before - prompt;
            let each = target.model.prices.output.unwrap_or_default();
            if left <= rust_decimal::Decimal::ZERO {
                output = 0;
            } else if !each.is_zero() {
                let fits = (left * rust_decimal::Decimal::from(1_000_000) / each).floor();
                output = output.min(u64::try_from(fits).unwrap_or(u64::MAX));
            }
        }
        (output >= LEAST_OUTPUT).then_some(output)
    }
}

/// The start of the message of an attempt there was no [`Room`] for, a `quota` error that is this server's.
const ROOM_REFUSED: &str = "the budget has no room for the call to model ";

/// Whether the call ended since its [`CallOptions::room`] had no place for another attempt.
pub fn room_refused(finish: &Finish) -> bool {
    finish
        .error()
        .is_some_and(|error| error.class == ErrorClass::Quota && error.message.starts_with(ROOM_REFUSED))
}

/// How a call is made, besides the request.
pub struct CallOptions<'a> {
    pub source: CallSource,
    pub user_id: Option<String>,
    pub run_id: Option<String>,
    pub step_seq: Option<i64>,
    pub cancel: CancelToken,
    /// When the whole call, retries included, must end.
    pub deadline: Option<Instant>,
    pub sink: Option<&'a mut dyn FnMut(Signal<'_>)>,
    /// An empty reply is asked again once with this user message after it.
    pub nudge: Option<String>,
    /// A reply cut at the output limit with no complete tool call is asked again once with twice the output.
    pub length_retry: bool,
    /// A context overflow goes here once; a request it returns is sent instead.
    pub compact: Option<CompactHook<'a>>,
    pub recorder: Option<Recorder<'a>>,
    /// For a caller on a script engine that it must lend for a step that may run a nested script (`ec.llm.stream`, a
    /// leaf host method that calls back): the steps that reach entities, the quota's admission and release and the
    /// `LlmCall` row, run inside it. Without it they run as they are.
    pub lend: Option<LendHook<'a>>,
    /// The idle limit, else the endpoint's `idle-timeout`.
    pub idle: Option<Duration>,
    /// Attempts for a retryable error, the first included.
    pub max_attempts: u32,
    /// The quota scope (`agent`, `api`) each attempt is admitted in, with the recorder's facade and the user: an
    /// attempt (a retry, the larger-output re-ask, a nudge) is checked with what it may use at most and reserves that
    /// until its `LlmCall` row is written ([`usage::admit`]); one refused ends the call with a `quota` error.
    pub quota: Option<&'static str>,
    /// What the provider's cache should still hold of the prompt, which the quota's reserve counts at the cache's price.
    pub cached: Option<CachedPrompt>,
    /// What is left of the caller's budget: no attempt is made that may use more, its output cut to what is left, and one
    /// whose prompt does not fit ends the call ([`room_refused`]). `None` bounds nothing.
    pub room: Option<Room>,
    /// Make the call though a transaction is open on this thread (the caller's explicit choice, `allowInTransaction`):
    /// it is suspended for the call and the call's deadline is cut to the time the transaction has left. Without it a
    /// call with a transaction open is refused ([`call`]).
    pub allow_in_transaction: bool,
    /// The content log may keep the call's bodies; false for words that are to be kept nowhere.
    pub log_content: bool,
}

impl<'a> CallOptions<'a> {
    pub fn new(source: CallSource) -> Self {
        Self {
            source,
            user_id: None,
            run_id: None,
            step_seq: None,
            cancel: CancelToken::new(),
            deadline: None,
            sink: None,
            nudge: None,
            length_retry: true,
            compact: None,
            recorder: None,
            lend: None,
            idle: None,
            max_attempts: classify::MAX_ATTEMPTS,
            quota: None,
            cached: None,
            room: None,
            allow_in_transaction: false,
            log_content: true,
        }
    }

    fn signal(&mut self, signal: Signal<'_>) {
        if let Some(sink) = self.sink.as_mut() {
            sink(signal);
        }
    }

    /// `step`, inside [`Self::lend`] when there is one; `None` when the lend did not see it to its end (it panicked,
    /// or the engine could not be lent: the hook keeps why).
    fn nested<R>(&mut self, step: impl FnOnce(&Self) -> R) -> Option<R> {
        let Some(lend) = self.lend.take() else {
            return Some(step(self));
        };
        let mut step = Some(step);
        let mut out = None;
        {
            let this = &*self;
            lend(&mut || {
                if let Some(step) = step.take() {
                    out = Some(step(this));
                }
            });
        }
        self.lend = Some(lend);
        out
    }
}

/// How long after a call a provider's prompt cache is counted on where the model sets no lifetime: 5 minutes (the
/// shortest a provider keeps one), less a margin.
pub const CACHE_HELD: Duration = Duration::from_secs(240);

/// How long after a call `target`'s prompt cache is counted on, less a margin: an Anthropic model's `cache-ttl` (an hour
/// gives 55 minutes, 5 minutes 4), an OpenAI model's `prompt-cache-ttl` (30 minutes gives 25, 12 hours 11), else
/// [`CACHE_HELD`].
pub fn cache_held(target: &Target) -> Duration {
    let minutes = |n: u64| Duration::from_secs(n * 60);
    match target.endpoint.protocol {
        crate::conf::ProtocolId::AnthropicMessages => match target.model.behavior.cache_ttl {
            crate::conf::CacheTtl::Hour => minutes(55),
            crate::conf::CacheTtl::FiveMinutes => minutes(4),
        },
        protocol @ (crate::conf::ProtocolId::ChatCompletions | crate::conf::ProtocolId::Responses) => {
            match target.model.behavior.prompt_cache_ttl.as_deref() {
                Some("30m") => minutes(25),
                // Chat Completions does not send 12h
                Some("12h") if protocol == crate::conf::ProtocolId::Responses => minutes(11 * 60),
                _ => CACHE_HELD,
            }
        }
        _ => CACHE_HELD,
    }
}

/// The prompt tokens an earlier call of the same conversation and model left in the provider's cache, and until when
/// they are counted on.
#[derive(Clone, Copy, Debug)]
pub struct CachedPrompt {
    pub tokens: u64,
    pub until: Instant,
}

/// The default nudge of an empty reply.
pub const EMPTY_NUDGE: &str = "Your last reply was empty. Answer the request, or call a tool.";

/// Send `request` to `target` and assemble the reply, with the retries, the re-ask, the nudge and the compaction the
/// options allow. The reply's finish says how it ended; an error is never returned.
///
/// A call is refused (a `bad-request` error, nothing sent) while a transaction is open on this thread, active or
/// suspended (plans/archive/High-Level-Review.md HL-041): suspending one does not free it, since its connection stays out of
/// the pool (parked, counted against the pool's maximum) and its locks stay held, and its deadline keeps running, so a
/// call that outlasts it is paid for and then rolled back with the caller's work. Make the call outside the
/// transaction (a service with `transaction="ignore"` called with none open, a screen transition with
/// `begin-transaction="false"`, an async task), or opt in with [`CallOptions::allow_in_transaction`]: the transaction
/// in place on the call log's group is then suspended for the call and resumed after it, and the call's deadline is
/// cut to the time that transaction has left. The `LlmCall` rows are always written in transactions of their own, so
/// the usage survives a rollback of the caller's work.
pub fn call(target: &Target, request: &ModelRequest, options: &mut CallOptions<'_>) -> Reply {
    use moqui_lib::object::Value;
    let telemetry = moqui_core::telemetry::current();
    let name = format!("{}:{}", target.endpoint.id, target.model.id);
    let started = Instant::now();
    let mut span = telemetry
        .as_ref()
        .filter(|telemetry| telemetry.artifact_enabled("AT_LLM").0)
        .map(|telemetry| {
            let mut span = telemetry.start_artifact_span("AT_LLM", &name, moqui_core::telemetry::SpanKind::Client);
            for (key, value) in [
                ("moqui.artifact.type", "AT_LLM"),
                ("moqui.artifact.name", name.as_str()),
                ("gen_ai.operation.name", "chat"),
                ("gen_ai.provider.name", target.endpoint.id.as_str()),
                ("gen_ai.request.model", target.model.name.as_str()),
            ] {
                span.set_attribute(key, Value::string(value));
            }
            span
        });
    let _trace = moqui_core::telemetry::attach(
        span.as_ref()
            .and_then(moqui_core::telemetry::Span::context)
            .or_else(moqui_core::telemetry::capture),
    );
    let reply = call_with_transaction(target, request, options);
    if let Some(telemetry) = &telemetry {
        let slow = telemetry.record_artifact("AT_LLM", &name, "view", Some("gen_ai"), started.elapsed().as_secs_f64());
        if let Some(span) = &mut span {
            span.set_attribute("moqui.artifact.slow", Value::Bool(slow));
        }
    }
    if let Some(mut span) = span {
        span.set_attribute(
            "gen_ai.response.model",
            Value::string(reply.model.as_deref().unwrap_or(&target.model.name)),
        );
        span.set_attribute(
            "gen_ai.usage.input_tokens",
            Value::I64(reply.usage.input.min(i64::MAX as u64) as i64),
        );
        span.set_attribute(
            "gen_ai.usage.output_tokens",
            Value::I64(reply.usage.output.min(i64::MAX as u64) as i64),
        );
        span.set_attribute(
            "gen_ai.response.finish_reasons",
            Value::List(vec![Value::string(reply.finish.as_str())]),
        );
        if let Some(error) = reply.finish.error() {
            span.set_error(error.class.as_str());
        }
        span.finish();
    }
    reply
}

/// The refusal of a call made with a transaction open and no opt-in.
pub const IN_TRANSACTION: &str = "a model call is not made while a transaction is open";

/// The refusal, logged, of a call to model `model_id` while a transaction is open on this thread and the caller did
/// not opt in (`allow`); `None` when the call may be made. [`call`] and `ec.llm.embed` share it.
pub(crate) fn transaction_refusal(model_id: &str, allow: bool) -> Option<String> {
    if allow || !moqui_core::transaction::thread_in_transaction() {
        return None;
    }
    tracing::warn!(
        "a call to model {model_id} was refused: a transaction is open on this thread and the caller did not opt in"
    );
    Some(format!(
        "{IN_TRANSACTION}: make it outside the transaction (a screen transition with begin-transaction=\"false\", a \
         service with transaction=\"ignore\" called with none open, an async task), or opt in with allowInTransaction"
    ))
}

fn call_with_transaction(target: &Target, request: &ModelRequest, options: &mut CallOptions<'_>) -> Reply {
    if let Some(refusal) = transaction_refusal(&target.model.id, options.allow_in_transaction) {
        let mut reply = Reply::empty();
        reply.finish = Finish::Error(ProviderError::new(ErrorClass::BadRequest, refusal));
        return reply;
    }
    let facade = options.recorder.as_ref().map(|recorder| recorder.facade);
    let suspended = outside_transaction(facade, &target.model.id, |ends| {
        // an opted-in call ends when the transaction it suspends would: past that the caller's work rolls back anyway
        if let Some(cut) = ends {
            options.deadline = Some(options.deadline.map_or(cut, |deadline| deadline.min(cut)));
        }
        call_unsuspended(target, request, options)
    });
    suspended.unwrap_or_else(|error| {
        let mut reply = Reply::empty();
        reply.finish = Finish::Error(ProviderError::new(ErrorClass::BadRequest, error.to_string()));
        reply
    })
}

/// Run `work`, a call to model `model_id` the caller opted to make with a transaction open, with the transaction in
/// place on the call log's group of `facade` suspended, and resume that transaction after it. `work` is given when
/// the transaction would end, to cut the call to; with no transaction in place it runs as is and is given `None`. A
/// transaction that does not resume is logged. [`call`] and `ec.llm.embed` share it.
///
/// # Errors
///
/// Returns why the transaction in place could not be suspended; `work` did not run.
pub(crate) fn outside_transaction<T>(
    facade: Option<&EntityFacade>,
    model_id: &str,
    work: impl FnOnce(Option<Instant>) -> T,
) -> Result<T, Error> {
    let in_place = facade
        .and_then(|facade| facade.transactions_for(usage::LLM_CALL).ok())
        .filter(moqui_core::transaction::TransactionManager::in_transaction);
    let Some(transactions) = in_place else {
        return Ok(work(None));
    };
    let ends = transactions
        .time_remaining()
        .map(|remaining| Instant::now() + remaining);
    let mut out = None;
    let suspended = transactions.run(
        moqui_core::transaction::TransactionAttribute::IgnoreSuspend,
        None,
        || {
            out = Some(work(ends));
            Ok(())
        },
    );
    match (out, suspended) {
        (Some(out), Ok(())) => Ok(out),
        (Some(out), Err(error)) => {
            tracing::error!("the transaction suspended for the call to model {model_id} did not resume: {error}");
            Ok(out)
        }
        (None, result) => {
            let message = result.err().map_or_else(String::new, |error| error.to_string());
            Err(Error::new(format!(
                "the transaction in place could not be suspended for the model call: {message}"
            )))
        }
    }
}

/// The pool member `endpoint` as a call to `target` takes it: directly, where the target is to be called so.
pub(crate) fn taken(target: &Target, endpoint: &EndpointConf) -> EndpointConf {
    EndpointConf {
        direct: endpoint.direct || target.endpoint.direct,
        ..endpoint.clone()
    }
}

fn call_unsuspended(target: &Target, request: &ModelRequest, options: &mut CallOptions<'_>) -> Reply {
    let protocol = protocol(target.endpoint.protocol);
    let mut request = Cow::Borrowed(request);
    let mut attempts = 0;
    let mut error_attempts = 0;
    let members = crate::helpers::pool::ordered(target, request.cache_key.as_deref().or(options.user_id.as_deref()));
    let mut member = 0;
    let mut routed = Cow::Borrowed(target);
    let mut usage = Usage::default();
    let mut call_ids = Vec::new();
    let (mut length_retried, mut nudged, mut compacted) = (false, false, false);
    loop {
        attempts += 1;
        if let Some(endpoint) = members.get(member) {
            routed.to_mut().endpoint = taken(target, endpoint);
        }
        let target = routed.as_ref();
        if attempts > 1 && crate::tools::documents::private(&request) {
            crate::tools::documents::omit(request.to_mut());
        }
        // the images are read for this target, when the caller did not; one that cannot be read for now is a failure
        // of this attempt, never a request without it
        let mut unread = None;
        if send::unresolved(&request) {
            let read = options.nested(|options| {
                let facade = options.recorder.as_ref().map(|recorder| recorder.facade);
                send::resolve(&request, target, facade)
            });
            match read.unwrap_or_else(|| Err(Error::new("the script engine was not lent"))) {
                Ok((pictures, _)) => request.to_mut().pictures = Some(pictures),
                Err(error) => unread = Some(error),
            }
        }
        let mut reply = match unread {
            Some(error) => {
                let mut reply = Reply::empty();
                let message = format!("an image of the request could not be read: {error}");
                reply.finish = Finish::Error(ProviderError::new(ErrorClass::Server, message));
                reply
            }
            None => match fit(target, &mut request, options, &usage) {
                Ok(()) => exchange(protocol, target, &request, options, attempts),
                Err(refusal) => {
                    let mut reply = Reply::empty();
                    reply.finish = Finish::Error(refusal);
                    reply
                }
            },
        };
        usage.add(&reply.usage);
        call_ids.append(&mut reply.call_ids);
        let out_of_time = options.deadline.is_some_and(|deadline| Instant::now() >= deadline);
        let again: Option<String> = match &reply.finish {
            Finish::Error(error) if !out_of_time && !options.cancel.is_canceled() => {
                error_attempts += 1;
                let accepted = !members.is_empty()
                    && (reply.first_token_ms.is_some()
                        || reply.text_deltas > 0
                        || !reply.text.is_empty()
                        || !reply.reasoning.is_empty()
                        || !reply.tool_calls.is_empty()
                        || !reply.bad_tool_calls.is_empty()
                        || reply.cut_tool_calls > 0
                        || reply.http_status.is_some_and(|s| (200..300).contains(&s)));
                let backoff = (!accepted && error_attempts < options.max_attempts)
                    .then(|| classify::backoff(error, error_attempts))
                    .flatten();
                match backoff {
                    Some(_) if member + 1 < members.len() => {
                        member += 1;
                        options.cached = None;
                        Some(format!("failover after {}", error.class.as_str()))
                    }
                    Some(wait) if options.deadline.is_none_or(|deadline| Instant::now() + wait < deadline) => {
                        // the provider's own text may quote the request
                        let what = if options.log_content {
                            usage::redact(&error.to_string(), &[])
                        } else {
                            error.class.as_str().to_string()
                        };
                        tracing::warn!(
                            "the call to model {} failed ({what}); attempt {} in {} ms",
                            target.model.id,
                            error_attempts + 1,
                            wait.as_millis()
                        );
                        if sleep_unless_canceled(wait, &options.cancel) {
                            Some(format!("retry after {}", error.class.as_str()))
                        } else {
                            reply.finish = Finish::Canceled;
                            None
                        }
                    }
                    _ => None,
                }
            }
            Finish::Length
                if options.length_retry && !length_retried && reply.tool_calls.is_empty() && !out_of_time =>
            {
                length_retried = true;
                let more = request
                    .max_output(target)
                    .unwrap_or(crate::tokens::DEFAULT_MAX_OUTPUT)
                    .saturating_mul(2)
                    .min(131_072);
                request.to_mut().max_output = Some(more);
                Some(format!(
                    "the reply was cut at the output limit; asking again with {more}"
                ))
            }
            Finish::Empty if !nudged && !out_of_time => match options.nudge.clone() {
                Some(nudge) => {
                    nudged = true;
                    request.to_mut().history.push(Message::user(nudge));
                    Some("the reply was empty; nudging".to_string())
                }
                None => None,
            },
            Finish::ContextOverflow if !compacted && !out_of_time => {
                compacted = true;
                match options.compact.as_mut().and_then(|compact| compact(&request)) {
                    Some(smaller) => {
                        request = Cow::Owned(smaller);
                        // the compaction rewrote what the cache holds
                        options.cached = None;
                        Some("the prompt was over the context window; compacted".to_string())
                    }
                    None => None,
                }
            }
            _ => None,
        };
        match again {
            Some(reason) => options.signal(Signal::Restart {
                attempt: attempts + 1,
                reason: &reason,
            }),
            None => {
                reply.usage = usage;
                reply.cost = usage::cost(&target.model.prices, &usage);
                reply.attempts = attempts;
                reply.call_ids = call_ids;
                reply.nudged = nudged;
                return reply;
            }
        }
    }
}

/// Sleep `wait` in short steps; false when the token was canceled meanwhile.
fn sleep_unless_canceled(wait: Duration, cancel: &CancelToken) -> bool {
    let until = Instant::now() + wait;
    while Instant::now() < until {
        if cancel.is_canceled() {
            return false;
        }
        std::thread::sleep(
            until
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(100)),
        );
    }
    !cancel.is_canceled()
}

/// One HTTP attempt, recorded.
fn exchange(
    protocol: &'static dyn Protocol,
    target: &Target,
    request: &ModelRequest,
    options: &mut CallOptions<'_>,
    attempt: u32,
) -> Reply {
    let started = Instant::now();
    let mut record = CallRecord::new(options.source, target);
    record.attempt = attempt;
    record.user_id.clone_from(&options.user_id);
    record.run_id.clone_from(&options.run_id);
    record.step_seq = options.step_seq;
    let log_content = options
        .recorder
        .as_ref()
        .is_some_and(|recorder| recorder.llm.conf().content_log.enabled)
        && options.log_content
        && !crate::tools::documents::private(request);
    let mut events_log = EventsLog::default();
    let mut first_token: Option<i64> = None;
    let mut http_status = None;
    let sent = pump::Sent::default();
    // admitted against the quotas first; the reservation is held until this attempt's row is written
    let admitted = options
        .nested(|options| admit_attempt(target, request, options))
        .unwrap_or_else(|| {
            Err(ProviderError::new(
                ErrorClass::BadRequest,
                format!("the quota of the call to model {} was not checked", target.model.id),
            ))
        });
    let reservation = match admitted {
        Ok(reservation) => reservation,
        Err(refusal) => {
            let mut reply = Reply::empty();
            reply.finish = Finish::Error(refusal);
            return reply;
        }
    };

    let mut assembler = Assembler::new();
    let outcome: Result<(), ProviderError> = (|| {
        let call = protocol
            .encode(request, target)
            .map_err(|error| ProviderError::new(ErrorClass::BadRequest, error.to_string()))?;
        if log_content {
            record.request_json = Some(send::logged(&call.body).to_string());
        }
        check_address(target).map_err(|message| ProviderError::new(ErrorClass::BadRequest, message))?;
        let Some(slot) = Slot::acquire(target, &options.cancel, options.deadline)? else {
            assembler.add(&ProviderEvent::Finish(Finish::Canceled));
            return Ok(());
        };
        let limit = options.deadline.map_or(DEFAULT_CALL_LIMIT, |deadline| {
            deadline.saturating_duration_since(Instant::now())
        });
        debug_assert!(
            !options.recorder.as_ref().is_some_and(|recorder| recorder
                .facade
                .transactions_for(usage::LLM_CALL)
                .is_ok_and(|transactions| transactions.in_transaction())),
            "a transaction is open across the call to model {}",
            target.model.id
        );
        let idle = options
            .idle
            .unwrap_or_else(|| Duration::from_secs(target.endpoint.idle_timeout.max(1)));
        let limits = pump::Limits::new(idle, options.deadline);
        // the request goes out on the reader thread, which keeps the endpoint's slot until it ends: once the call is
        // canceled the request's connection is closed, so the server stops and the slot is given back
        let opener: pump::Opener = {
            let target = target.clone();
            let sent = sent.clone();
            sent.set(true);
            Box::new(move |abort| {
                protocol
                    .open(&call, &target, limit, &abort)
                    .map(|opened| (opened.status, opened.headers, opened.reader))
                    .map_err(|error| {
                        if moqui_lib::http::never_sent(&error) {
                            sent.set(false);
                        }
                        error.to_string()
                    })
            })
        };
        let (status, headers, stream) = match pump::open(opener, slot, &limits, &options.cancel) {
            pump::Opened::Head {
                status,
                headers,
                stream,
            } => (status, headers, stream),
            pump::Opened::Failed(message) => {
                let class = if message.contains("timed out") || message.contains("timeout") {
                    ErrorClass::Timeout
                } else {
                    ErrorClass::Network
                };
                return Err(ProviderError::new(class, message));
            }
            pump::Opened::Ended(pump::End::Canceled) => {
                assembler.add(&ProviderEvent::Finish(Finish::Canceled));
                return Ok(());
            }
            pump::Opened::Ended(pump::End::Idle) => {
                return Err(ProviderError::new(
                    ErrorClass::Timeout,
                    format!("no response headers from the model within {} s", idle.as_secs_f64()),
                ));
            }
            pump::Opened::Ended(end) => {
                return Err(ProviderError::new(
                    ErrorClass::Timeout,
                    format!("the call ended before the response headers ({end:?})"),
                ));
            }
        };
        http_status = Some(status);
        if !(200..300).contains(&status) {
            let (body, _) = read_capped(stream, &limits, &options.cancel, MAX_ERROR_BODY);
            let mut error = protocol.classify(status, &headers, &body);
            error.status = Some(status);
            if log_content {
                record.response_json = Some(body);
            }
            return Err(error);
        }
        let content_type = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            .map(|(_, value)| value.to_ascii_lowercase())
            .unwrap_or_default();
        let mut decoder = protocol.decoder();
        let mut events = Vec::new();
        if content_type.contains("application/json") {
            let (body, end) = read_capped(stream, &limits, &options.cancel, MAX_JSON_BODY);
            if end == pump::End::Canceled {
                assembler.add(&ProviderEvent::Finish(Finish::Canceled));
                return Ok(());
            }
            let json: Json = serde_json::from_str(&body).map_err(|error| {
                ProviderError::new(ErrorClass::Server, format!("the response is not JSON: {error}"))
            })?;
            if classify::error_fields(&json).is_some() && json.get("choices").is_none() && json.get("output").is_none()
            {
                return Err(protocol.classify(status, &headers, &body));
            }
            decoder.body(&json, &mut events);
            if !events.iter().any(|event| matches!(event, ProviderEvent::Finish(_))) {
                decoder.end(&mut events);
            }
        } else {
            let mut parser = sse::SseParser::new();
            let mut finished = false;
            let mut failure: Option<ProviderError> = None;
            let cancel = options.cancel.clone();
            let mut read = 0_usize;
            let end = stream.pump(&limits, &cancel, |bytes| {
                read = read.saturating_add(bytes.len());
                if read > MAX_STREAM {
                    failure = Some(ProviderError::new(
                        ErrorClass::Server,
                        format!("the model's stream is over {} MiB", MAX_STREAM / (1024 * 1024)),
                    ));
                    return false;
                }
                let frames = match parser.push(bytes) {
                    Ok(frames) => frames,
                    Err(message) => {
                        failure = Some(ProviderError::new(ErrorClass::Server, message));
                        return false;
                    }
                };
                for frame in frames {
                    if frame.is_done() {
                        finished = true;
                        return false;
                    }
                    let mut out = Vec::new();
                    decoder.frame(&frame, &mut out);
                    for event in &out {
                        if matches!(event, ProviderEvent::Finish(_)) {
                            finished = true;
                        }
                    }
                    events.extend(out);
                    if finished {
                        return false;
                    }
                }
                deliver(
                    &mut events,
                    &mut assembler,
                    options,
                    &mut events_log,
                    log_content,
                    &mut first_token,
                    started,
                );
                true
            });
            if let Some(failure) = failure {
                deliver(
                    &mut events,
                    &mut assembler,
                    options,
                    &mut events_log,
                    log_content,
                    &mut first_token,
                    started,
                );
                return Err(failure);
            }
            match end {
                pump::End::Canceled => {
                    deliver(
                        &mut events,
                        &mut assembler,
                        options,
                        &mut events_log,
                        log_content,
                        &mut first_token,
                        started,
                    );
                    assembler.add(&ProviderEvent::Finish(Finish::Canceled));
                    return Ok(());
                }
                pump::End::Deadline => {
                    deliver(
                        &mut events,
                        &mut assembler,
                        options,
                        &mut events_log,
                        log_content,
                        &mut first_token,
                        started,
                    );
                    return Err(ProviderError::new(ErrorClass::Timeout, "the call passed its deadline"));
                }
                pump::End::Idle => {
                    deliver(
                        &mut events,
                        &mut assembler,
                        options,
                        &mut events_log,
                        log_content,
                        &mut first_token,
                        started,
                    );
                    return Err(ProviderError::new(
                        ErrorClass::Timeout,
                        format!("no bytes from the model for {} s", idle.as_secs_f64()),
                    ));
                }
                pump::End::Failed(message) => {
                    deliver(
                        &mut events,
                        &mut assembler,
                        options,
                        &mut events_log,
                        log_content,
                        &mut first_token,
                        started,
                    );
                    return Err(ProviderError::new(ErrorClass::Network, message));
                }
                pump::End::Done | pump::End::Stopped => {
                    if !finished {
                        if let Some(frame) = parser.finish() {
                            if !frame.is_done() {
                                decoder.frame(&frame, &mut events);
                            }
                        }
                    }
                    if !events.iter().any(|event| matches!(event, ProviderEvent::Finish(_))) && !assembler.has_finish()
                    {
                        decoder.end(&mut events);
                    }
                }
            }
        }
        deliver(
            &mut events,
            &mut assembler,
            options,
            &mut events_log,
            log_content,
            &mut first_token,
            started,
        );
        Ok(())
    })();
    if let Err(error) = outcome {
        let event = ProviderEvent::Finish(error.into_finish());
        let mut events = vec![event];
        deliver(
            &mut events,
            &mut assembler,
            options,
            &mut events_log,
            log_content,
            &mut first_token,
            started,
        );
    }
    let mut reply = assembler.finish(target);
    reply.http_status = http_status;
    reply.first_token_ms = first_token;
    record.duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
    record.first_token_ms = first_token;
    record.http_status = http_status;
    record.finish = Some(reply.finish.as_str().to_string());
    if let Some(error) = reply.finish.error() {
        record.error_class = Some(error.class.as_str().to_string());
        // a provider's error may quote the request, so it is content; the class says what went wrong without it
        record.error_text = options.log_content.then(|| error.to_string());
    }
    record.usage = reply.usage;
    record.usage_estimated = reply.usage_estimated && !reply.usage.is_zero();
    // the server read the prompt of a call its caller stopped, or that broke off or ran out of time, though it told no
    // usage: the row has an estimate, so the quotas count it. The reply's own usage stays what the server told
    if record.usage.is_zero() && unanswered(target, &reply, sent.get()) {
        let calls = reply.tool_calls.iter();
        let output = reply.text.chars().count()
            + reply.reasoning.chars().count()
            + calls
                .map(|call| call.name.chars().count() + call.arguments.to_string().chars().count())
                .sum::<usize>();
        record.usage = prompt_usage(target, request, options);
        record.usage.output = crate::tokens::Estimator::for_model(&target.model).tokens_of_chars(output);
        record.usage_estimated = true;
    }
    if log_content
        && record.response_json.is_none()
        && !reply.tool_calls.iter().any(crate::tools::documents::reads_document)
    {
        record.response_json = Some(events_log.into_json());
    }
    // the row and the reservation's release reach entities: in the caller's lend, if it has one
    let recorded = options.nested(|options| {
        let call_id = options
            .recorder
            .as_ref()
            .map(|recorder| recorder.llm.record_call(recorder.facade, target, &record));
        drop(reservation);
        call_id
    });
    match recorded {
        Some(Some(Ok(call_id))) => reply.call_ids.push(call_id),
        Some(Some(Err(error))) => tracing::error!("the call to model {} was not logged: {error}", target.model.id),
        Some(None) => {}
        None => tracing::error!("the call to model {} was not logged: the lend failed", target.model.id),
    }
    reply
}

/// Whether an attempt that told no usage was one the model server worked on: it was `sent`, and ended by its caller, a
/// limit or a broken connection. An error the server answered is not one, nor a call in this process.
fn unanswered(target: &Target, reply: &Reply, sent: bool) -> bool {
    let cut = match &reply.finish {
        Finish::Canceled => true,
        Finish::Error(error) => matches!(error.class, ErrorClass::Timeout | ErrorClass::Network),
        _ => false,
    };
    let answered = reply.http_status.is_none_or(|status| (200..300).contains(&status));
    sent && cut && answered && !target.endpoint.protocol.in_process()
}

/// The start of the message of an attempt the quota refused ([`admit_attempt`]), a `quota` error that is this
/// server's, not the provider's.
pub const QUOTA_REFUSED: &str = "the LLM quota does not allow the call: ";

/// Why the quota refused the attempt, when `finish` is one it refused.
pub fn quota_refused(finish: &Finish) -> Option<&str> {
    finish
        .error()
        .filter(|error| error.class == ErrorClass::Quota)
        .and_then(|error| error.message.strip_prefix(QUOTA_REFUSED))
}

/// The most of a streamed reply the content log keeps, as the gateway's: past it, the events are left out and the log
/// ends with a note that it was cut.
pub(crate) const MAX_LOGGED_EVENTS: usize = 1024 * 1024;

/// The decoded events of an attempt, for the content log, up to [`MAX_LOGGED_EVENTS`] bytes.
#[derive(Default)]
struct EventsLog {
    events: Vec<Json>,
    bytes: usize,
    cut: bool,
}

impl EventsLog {
    fn push(&mut self, event: Json) {
        if self.cut {
            return;
        }
        let size = event.to_string().len();
        if self.bytes + size > MAX_LOGGED_EVENTS {
            self.cut = true;
            return;
        }
        self.bytes += size;
        self.events.push(event);
    }

    fn into_json(mut self) -> String {
        if self.cut {
            self.events
                .push(serde_json::json!({"type": "log_cut", "maxBytes": MAX_LOGGED_EVENTS}));
        }
        Json::Array(self.events).to_string()
    }
}

/// What an attempt of `request` uses before its first output token: its prompt, estimated from the request's characters,
/// with the part `options.cached` expects from the provider's cache.
fn prompt_usage(target: &Target, request: &ModelRequest, options: &CallOptions<'_>) -> Usage {
    let chars = crate::tokens::RequestChars::sent(request, target).total();
    let input = crate::tokens::Estimator::for_model(&target.model).tokens_of_chars(chars)
        + ImageRule::of(target).of_request(request);
    let cached_input = options
        .cached
        .filter(|cached| Instant::now() < cached.until)
        .map_or(0, |cached| cached.tokens.min(input));
    Usage {
        input,
        cached_input,
        ..Usage::default()
    }
}

/// Cut the output of the next attempt to what `options.room` has left after `spent`, or refuse it.
fn fit(
    target: &Target,
    request: &mut Cow<'_, ModelRequest>,
    options: &CallOptions<'_>,
    spent: &Usage,
) -> Result<(), ProviderError> {
    let Some(room) = options.room else {
        return Ok(());
    };
    let output = u64::from(request.max_output(target).unwrap_or(crate::tokens::DEFAULT_MAX_OUTPUT));
    let fits = room.output(target, &prompt_usage(target, request, options), output, spent);
    let Some(fits) = fits else {
        return Err(ProviderError::new(
            ErrorClass::Quota,
            format!("{ROOM_REFUSED}{}", target.model.id),
        ));
    };
    if fits < output {
        request.to_mut().max_output = u32::try_from(fits).ok();
    }
    Ok(())
}

/// Admit one attempt in `options.quota`'s scope, for the user and with the recorder's facade: what it may use at most
/// is its prompt (estimated from the request's characters; the part `options.cached` expects from the provider's cache
/// as a cache read) and its output limit. With no scope, user or recorder, no
/// quota applies. A refusal is the attempt's `quota` error; a check that fails is logged and lets the attempt go, as
/// the quota check before the run has passed.
fn admit_attempt(
    target: &Target,
    request: &ModelRequest,
    options: &CallOptions<'_>,
) -> Result<Option<usage::Reservation>, ProviderError> {
    let (Some(scope), Some(user_id), Some(recorder)) = (options.quota, options.user_id.as_deref(), &options.recorder)
    else {
        return Ok(None);
    };
    let most = Usage {
        output: u64::from(request.max_output(target).unwrap_or(crate::tokens::DEFAULT_MAX_OUTPUT)),
        ..prompt_usage(target, request, options)
    };
    let ttl = options.deadline.map_or(DEFAULT_CALL_LIMIT, |deadline| {
        deadline.saturating_duration_since(Instant::now())
    }) + Duration::from_secs(60);
    let admission = usage::Admission {
        user_id: Some(user_id),
        scope,
        client: None,
        reserve: usage::Reserve {
            tokens: most.quota_tokens(),
            cost: usage::cost(&target.model.prices, &most).unwrap_or_default(),
        },
        ttl,
    };
    let now = jiff::Timestamp::now().as_millisecond();
    match usage::admit(recorder.facade, &recorder.llm.conf().limits, &admission, now) {
        Ok(Ok(reservation)) => Ok(Some(reservation)),
        Ok(Err(refusal)) => Err(ProviderError::new(
            ErrorClass::Quota,
            format!("{QUOTA_REFUSED}{}", refusal.reason),
        )),
        Err(error) => {
            tracing::error!(
                "the quota of the call to model {} could not be checked; it goes on: {error}",
                target.model.id
            );
            Ok(None)
        }
    }
}

/// A response [`open_json`] opened: its status, its headers and its body.
pub(crate) type OpenedJson = (u16, Vec<(String, String)>, pump::Stream);

/// Open a POST of `body` to `url` on `target`'s endpoint for a caller that reads the response itself (the gateway, the
/// embedder): the endpoint's auth and headers with `accept`, its address check and its slot, sent on a reader thread that
/// keeps the slot until it ends, with the response headers waited for as [`exchange`] waits for them. Once `cancel` is
/// set, or the caller drops the stream, the request's connection is closed and the slot given back. `None` when
/// `cancel` was set first.
///
/// # Errors
///
/// Returns the error of a request that could not be sent or got no response headers.
pub(crate) fn open_json(
    target: &Target,
    url: &str,
    body: &Json,
    accept: &str,
    limits: &pump::Limits,
    cancel: &CancelToken,
) -> Result<Option<OpenedJson>, ProviderError> {
    let body = serde_json::to_vec(body)
        .map_err(|error| ProviderError::new(ErrorClass::BadRequest, format!("the request body: {error}")))?;
    open_body(
        target,
        url,
        bytes::Bytes::from(body),
        "application/json",
        accept,
        limits,
        cancel,
    )
}

/// [`open_json`] with a body of `content_type` (the gateway's multipart form for `/v1/audio/transcriptions`).
///
/// # Errors
///
/// As [`open_json`].
pub(crate) fn open_body(
    target: &Target,
    url: &str,
    body: bytes::Bytes,
    content_type: &str,
    accept: &str,
    limits: &pump::Limits,
    cancel: &CancelToken,
) -> Result<Option<OpenedJson>, ProviderError> {
    if target.endpoint.protocol.in_process() {
        let what = match target.endpoint.protocol {
            ProtocolId::Local => "the built-in engine",
            _ => "the scripted fake",
        };
        return Err(ProviderError::new(
            ErrorClass::BadRequest,
            format!("endpoint {} is {what}, which has no HTTP API", target.endpoint.id),
        ));
    }
    check_address(target).map_err(|message| ProviderError::new(ErrorClass::BadRequest, message))?;
    let Some(slot) = Slot::acquire(target, cancel, limits.deadline)? else {
        return Ok(None);
    };
    let mut headers = http_headers(target);
    headers.retain(|(name, _)| !name.eq_ignore_ascii_case("accept") && !name.eq_ignore_ascii_case("content-type"));
    headers.push(("Accept".to_string(), accept.to_string()));
    headers.push(("Content-Type".to_string(), content_type.to_string()));
    let limit = limits.deadline.map_or(DEFAULT_CALL_LIMIT, |deadline| {
        deadline.saturating_duration_since(Instant::now())
    });
    let request = post_request(&target.endpoint, url.to_string(), headers, body, limit);
    let certificate = target.endpoint.helper_certificate.clone();
    let direct = target.endpoint.direct;
    let sent = limits.sent.clone();
    sent.set(true);
    let opener: pump::Opener = Box::new(move |abort| {
        open_endpoint(request, certificate.as_deref(), direct, &abort)
            .map(|opened| (opened.status, opened.headers, opened.reader))
            .map_err(|error| {
                if moqui_lib::http::never_sent(&error) {
                    sent.set(false);
                }
                error.to_string()
            })
    });
    match pump::open(opener, slot, limits, cancel) {
        pump::Opened::Head {
            status,
            headers,
            stream,
        } => Ok(Some((status, headers, stream))),
        pump::Opened::Failed(message) => {
            // the client's own timeout is the deadline, and its message may not say it timed out
            let at_deadline = limits
                .deadline
                .is_some_and(|deadline| Instant::now() + Duration::from_millis(100) >= deadline);
            let class = if at_deadline || message.contains("timed out") || message.contains("timeout") {
                ErrorClass::Timeout
            } else {
                ErrorClass::Network
            };
            Err(ProviderError::new(class, message))
        }
        pump::Opened::Ended(pump::End::Canceled) => Ok(None),
        pump::Opened::Ended(end) => Err(ProviderError::new(
            ErrorClass::Timeout,
            format!("no response headers from the model server ({end:?})"),
        )),
    }
}

/// Open `call` on `target`'s in-process protocol (the built-in engine, `local`) for a caller that reads the response
/// itself (the gateway's chat): the endpoint's slot, the protocol's own [`Protocol::open`] on a reader thread that keeps
/// the slot until it ends, and the response headers waited for as [`open_json`] waits for them. Once `cancel` is set, or
/// the caller drops the stream, the engine's call is stopped and the slot given back. `None` when `cancel` was set first.
///
/// # Errors
///
/// Returns the error of a call that could not be opened or got no response headers.
pub(crate) fn open_in_process(
    target: &Target,
    call: &HttpCall,
    limits: &pump::Limits,
    cancel: &CancelToken,
) -> Result<Option<OpenedJson>, ProviderError> {
    let Some(slot) = Slot::acquire(target, cancel, limits.deadline)? else {
        return Ok(None);
    };
    let limit = limits.deadline.map_or(DEFAULT_CALL_LIMIT, |deadline| {
        deadline.saturating_duration_since(Instant::now())
    });
    let protocol = protocol(target.endpoint.protocol);
    let opener: pump::Opener = {
        let call = call.clone();
        let target = target.clone();
        Box::new(move |abort| {
            protocol
                .open(&call, &target, limit, &abort)
                .map(|opened| (opened.status, opened.headers, opened.reader))
                .map_err(|error| error.to_string())
        })
    };
    match pump::open(opener, slot, limits, cancel) {
        pump::Opened::Head {
            status,
            headers,
            stream,
        } => Ok(Some((status, headers, stream))),
        pump::Opened::Failed(message) => Err(ProviderError::new(ErrorClass::Server, message)),
        pump::Opened::Ended(pump::End::Canceled) => Ok(None),
        pump::Opened::Ended(end) => Err(ProviderError::new(
            ErrorClass::Timeout,
            format!("the built-in engine did not start its answer ({end:?})"),
        )),
    }
}

/// Pass decoded events to the assembler and the caller.
fn deliver(
    events: &mut Vec<ProviderEvent>,
    assembler: &mut Assembler,
    options: &mut CallOptions<'_>,
    log: &mut EventsLog,
    log_content: bool,
    first_token: &mut Option<i64>,
    started: Instant,
) {
    for event in events.drain(..) {
        if first_token.is_none()
            && matches!(
                event,
                ProviderEvent::Text { .. } | ProviderEvent::Reasoning { .. } | ProviderEvent::ToolStart { .. }
            )
        {
            *first_token = Some(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX));
        }
        if log_content {
            log.push(event.to_json());
        }
        assembler.add(&event);
        options.signal(Signal::Event(&event));
    }
}

/// Read a body to its end or `max` bytes, as text.
pub(crate) fn read_capped(
    stream: pump::Stream,
    limits: &pump::Limits,
    cancel: &CancelToken,
    max: usize,
) -> (String, pump::End) {
    let mut bytes = Vec::new();
    let end = stream.pump(limits, cancel, |chunk| {
        let room = max.saturating_sub(bytes.len());
        bytes.extend_from_slice(&chunk[..chunk.len().min(room)]);
        bytes.len() < max
    });
    (String::from_utf8_lossy(&bytes).into_owned(), end)
}

/// An endpoint URL with an internal address that is not loopback (`moqui_lib::net::internal_address`: private,
/// link-local, shared and the other ranges that are not public) needs `allow-private-network` (or `local`); loopback
/// (LM Studio, llama.cpp and Ollama on the same machine) is always allowed. The host is read as the URL parser reads
/// it, so a numeric host (`http://2852039166/`) is the address it stands for, and an IPv4-mapped IPv6 address is the
/// IPv4 one. A host name is looked up and each of its addresses checked (SEC-OUT-11); a name that does not resolve is
/// left to the call, which fails. The lookup is the call's own resolver's to repeat: the URL is admin configuration.
pub(crate) fn check_address(target: &Target) -> Result<(), String> {
    let endpoint = &target.endpoint;
    if endpoint.protocol.in_process() || endpoint.allow_private_network || endpoint.local {
        return Ok(());
    }
    let addresses = match moqui_lib::http::host_address(&endpoint.url) {
        Some(address) => vec![address],
        None => resolved(&endpoint.url),
    };
    let refused = |address: &std::net::IpAddr| {
        let address = unmapped(*address);
        moqui_lib::net::internal_address(address) && !address.is_loopback()
    };
    if let Some(address) = addresses.iter().find(|address| refused(address)) {
        return Err(format!(
            "endpoint {} is at the private address {address}; set allow-private-network (allowPrivateNetwork) to call it",
            endpoint.id
        ));
    }
    Ok(())
}

/// The IPv4 address an IPv4-mapped IPv6 one is.
fn unmapped(address: std::net::IpAddr) -> std::net::IpAddr {
    match address {
        std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(address, std::net::IpAddr::V4),
        std::net::IpAddr::V4(_) => address,
    }
}

/// Why a call to `target` may leave this organization's network as far as its address tells, for the log; none when it stays
/// inside: each endpoint it may go to (its own, or those of its pool) is in this process, or is marked local and has an
/// address that resolves only to those of the own network ([`moqui_lib::net::inside_address`]), but for link-local ones beside
/// them, which no call reaches. A name that does not resolve is not inside. The call holds its own lookup to the same
/// ([`EndpointConf::direct`]). What a program at such an address does with the words is not known here.
pub(crate) fn not_inside(target: &Target) -> Option<String> {
    let away = |endpoint: &EndpointConf| {
        if endpoint.protocol.in_process() {
            return None;
        }
        if !endpoint.local {
            return Some(format!("endpoint {} is not marked local", endpoint.id));
        }
        let url = endpoint.request_url();
        let addresses = match moqui_lib::http::host_address(&url) {
            Some(address) => vec![address],
            None => resolved(&url),
        };
        let (beside, reached): (Vec<_>, Vec<_>) = addresses
            .into_iter()
            .partition(|address| moqui_lib::net::link_local_address(*address));
        let named = |addresses: &[std::net::IpAddr]| {
            let addresses: Vec<String> = addresses.iter().map(ToString::to_string).collect();
            Some(format!("endpoint {} is at {}", endpoint.id, addresses.join(", ")))
        };
        let outside: Vec<_> = reached
            .iter()
            .copied()
            .filter(|address| !moqui_lib::net::inside_address(*address))
            .collect();
        match (outside.is_empty(), reached.is_empty(), beside.is_empty()) {
            (false, ..) => named(&outside),
            (_, false, _) => None,
            (_, _, false) => named(&beside),
            _ => Some(format!("endpoint {} has no address", endpoint.id)),
        }
    };
    goes_to(target).find_map(away)
}

/// The endpoints a call to `target` may go to: the members of its pool, or its own where it has none.
pub(crate) fn goes_to(target: &Target) -> impl Iterator<Item = &EndpointConf> {
    let own = target.endpoint.members.is_empty().then_some(&target.endpoint);
    own.into_iter()
        .chain(target.endpoint.members.iter().map(|member| &member.endpoint))
}

/// The addresses the host name of `url` resolves to; none when it has no name or does not resolve.
fn resolved(url: &str) -> Vec<std::net::IpAddr> {
    use std::net::ToSocketAddrs;
    let Some((host, port)) = moqui_lib::http::host_and_port(url) else {
        return Vec::new();
    };
    (host.as_str(), port)
        .to_socket_addrs()
        .map(|found| found.map(|address| address.ip()).collect())
        .unwrap_or_default()
}

/// The calls in flight per endpoint, against the endpoint's `max-concurrent` and the model's `max-concurrency`. Counted
/// on this node only: a cluster of `n` nodes lets up to `n` times the limit through (as the requests per minute,
/// `usage::take_request`).
static SLOTS: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);
static SLOT_FREED: Condvar = Condvar::new();

pub(crate) fn in_flight(id: &str) -> u32 {
    lock(&SLOTS)
        .as_ref()
        .and_then(|slots| slots.get(id))
        .copied()
        .unwrap_or_default()
}

pub(crate) struct Slot {
    key: Option<String>,
}

impl Slot {
    /// A slot of the endpoint, `None` when the cancel token was set while waiting for one.
    pub(crate) fn acquire(
        target: &Target,
        cancel: &CancelToken,
        deadline: Option<Instant>,
    ) -> Result<Option<Self>, ProviderError> {
        let limit = match (target.endpoint.max_concurrent, target.model.behavior.max_concurrency) {
            (Some(left), Some(right)) => Some(left.min(right)),
            (left, right) => left.or(right),
        };
        let Some(limit) = limit.filter(|limit| *limit > 0) else {
            return Ok(Some(Self { key: None }));
        };
        let key = target.endpoint.id.clone();
        let mut slots = lock(&SLOTS);
        loop {
            let used = slots.get_or_insert_with(HashMap::new).entry(key.clone()).or_insert(0);
            if *used < limit {
                *used += 1;
                return Ok(Some(Self { key: Some(key) }));
            }
            if cancel.is_canceled() {
                return Ok(None);
            }
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                return Err(ProviderError::new(
                    ErrorClass::Timeout,
                    format!("endpoint {key} had no free slot before the deadline"),
                ));
            }
            slots = wait_timeout(&SLOT_FREED, slots, Duration::from_millis(200)).0;
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(key) = &self.key {
            let mut slots = lock(&SLOTS);
            if let Some(used) = slots.get_or_insert_with(HashMap::new).get_mut(key) {
                *used = used.saturating_sub(1);
            }
            SLOT_FREED.notify_all();
        }
    }
}

/// A count from JSON, as a number or numeric text.
pub(crate) fn count(value: Option<&Json>) -> u64 {
    match value {
        Some(Json::Number(number)) => number
            .as_u64()
            .or_else(|| number.as_f64().map(|n| n.max(0.0) as u64))
            .unwrap_or(0),
        Some(Json::String(text)) => text.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

/// Text from JSON; empty is `None`.
pub(crate) fn text(value: Option<&Json>) -> Option<String> {
    value
        .and_then(Json::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// Whether `value` fits `schema`, for the subset a structured reply is checked against: `type` (one or a list),
/// `required`, `properties`, `enum`, `const` and `items`. Out: the first mismatch, with its path.
///
/// # Errors
///
/// Returns where and why the value does not fit.
pub fn check_schema(value: &Json, schema: &Json) -> Result<(), String> {
    check_at(value, schema, "$")
}

fn check_at(value: &Json, schema: &Json, path: &str) -> Result<(), String> {
    if let Some(constant) = schema.get("const") {
        if constant != value {
            return Err(format!("{path} must be {constant}"));
        }
    }
    if let Some(values) = schema.get("enum").and_then(Json::as_array) {
        if !values.contains(value) {
            return Err(format!("{path} must be one of {}", Json::Array(values.clone())));
        }
    }
    let fits = |kind: &str| match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => true,
    };
    match schema.get("type") {
        Some(Json::String(kind)) if !fits(kind) => {
            return Err(format!("{path} must be {kind}, not {}", kind_of(value)));
        }
        Some(Json::Array(kinds)) if !kinds.iter().filter_map(Json::as_str).any(fits) => {
            return Err(format!(
                "{path} must be one of the types {}",
                Json::Array(kinds.clone())
            ));
        }
        _ => {}
    }
    if let Json::Object(map) = value {
        if let Some(required) = schema.get("required").and_then(Json::as_array) {
            for name in required.iter().filter_map(Json::as_str) {
                if !map.contains_key(name) {
                    return Err(format!("{path}.{name} is required"));
                }
            }
        }
        if let Some(Json::Object(properties)) = schema.get("properties") {
            for (name, property) in properties {
                if let Some(child) = map.get(name) {
                    check_at(child, property, &format!("{path}.{name}"))?;
                }
            }
            if schema.get("additionalProperties") == Some(&Json::Bool(false)) {
                if let Some(extra) = map.keys().find(|name| !properties.contains_key(*name)) {
                    return Err(format!("{path}.{extra} is not allowed"));
                }
            }
        }
    }
    if let (Json::Array(items), Some(item_schema)) = (value, schema.get("items")) {
        for (index, item) in items.iter().enumerate() {
            check_at(item, item_schema, &format!("{path}[{index}]"))?;
        }
    }
    Ok(())
}

/// The JSON of a structured reply: the whole text, else inside a code fence, else from its first `{` or `[` to the
/// matching last one.
///
/// # Errors
///
/// Returns an error when no JSON is found.
pub fn reply_json(text: &str) -> Result<Json, String> {
    let trimmed = text.trim();
    if let Ok(value) = serde_json::from_str::<Json>(trimmed) {
        return Ok(value);
    }
    let unfenced = trimmed
        .strip_prefix("```")
        .map(|rest| rest.strip_prefix("json").unwrap_or(rest))
        .and_then(|rest| rest.rsplit_once("```").map(|(inner, _)| inner.trim()));
    if let Some(Ok(value)) = unfenced.map(serde_json::from_str::<Json>) {
        return Ok(value);
    }
    for (open, close) in [('{', '}'), ('[', ']')] {
        if let (Some(start), Some(end)) = (trimmed.find(open), trimmed.rfind(close)) {
            if start < end {
                if let Ok(value) = serde_json::from_str::<Json>(&trimmed[start..=end]) {
                    return Ok(value);
                }
            }
        }
    }
    Err("the reply is not JSON".to_string())
}
