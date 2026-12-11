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

//! The OpenAI-compatible gateway (plans/archive/LLM-A2A-Assist.md 4.17, D10; docs/ai/Gateway.md), off by default (`llm-facade`
//! `gateway enabled`): internal tools and scripts call the configured models at `/llm/v1` with their own keys, under
//! the central keys, quotas and usage log.
//!
//! - `GET /models` lists the aliases the caller may use, `GET /models/{alias}` one of them;
//!   `POST /chat/completions` (streaming or not), `POST /responses` and `POST /embeddings` pass a request through to
//!   the alias's model. An alias (`gateway/alias` in the conf, an `LlmModelAlias` row over it) names a model or a
//!   feature whose binding it follows; the request's `model` must be one, else 404 `model_not_found`.
//! - Chat Completions goes to a `chat-completions` endpoint and Responses to a `responses` one; embeddings to either
//!   (their `/v1/embeddings`). A model on the built-in engine (the `local` protocol, plans/archive/Machine-Learning.md
//!   §2.2) answers in this process: embeddings with the OpenAI-shaped list ([`local_embeddings`]), and a chat model
//!   both Chat Completions and Responses, the request read into the local protocol's chat and its events back into the
//!   API's answer ([`local_chat`]). The upstream body is the request's allowlisted fields ([`Kind::fields`]; any other
//!   is 400 `unsupported_parameter`, so nothing the caller sends reaches another API or a base URL), with the model's
//!   patches over them ([`provider::apply_model_patches`]), `n` only 1, the output limits clamped to the model's
//!   `max-output`, `model` set to the provider's name, and the endpoint's key and headers; the caller's headers are
//!   never sent on. A stream gets `stream_options.include_usage` (Chat Completions) so its usage is known; the usage
//!   chunk is passed on only when the caller asked for it. Responses is sent with `store: false`.
//! - No tool runs here: function tool definitions pass through to the model and its tool calls back to the caller; any
//!   other tool type (hosted search, code interpreter, MCP) is 400.
//! - Audio (plans/archive/Machine-Learning.md §2.6, "The gateway"): `POST /audio/transcriptions` takes OpenAI's
//!   `multipart/form-data` form ([`prepare_transcription`]: a `file`, at most the assist `max-audio-bytes`, and a few
//!   short text fields) and `POST /audio/speech` OpenAI's JSON, for a model on a `chat-completions` or `responses`
//!   endpoint (its `/v1/audio/...`, a form or JSON the gateway builds, never the caller's) or on the built-in engine
//!   (the `local` protocol: WAV or Ogg Opus in; WAV, PCM or Ogg Opus out, PCM streamed as the model speaks). Their use
//!   is estimated at a token a kilobyte of audio, plus the prompt or the text.
//! - Auth is `Authorization: Bearer <login key or app password>` (what OpenAI clients send) or HTTP Basic with an app
//!   password, over TLS, a believed proxy's https or loopback; the user needs `LlmGatewayUse`. An app password (made
//!   for DAV, SFTP or git) opens the gateway only when an `LlmApiClient` with the `gateway` scope names it, whatever
//!   `require-client` says; with `require-client` (the default) an account's login key needs one too, and a key made
//!   for the gateway alone (`UserLoginKey.scope` `gateway`) is its own client. The client's `allowedAliases` and
//!   limits then apply.
//! - Before a call: the user's quota for the `gateway` scope and the client's daily tokens and cost, each with the
//!   most the call may use (its prompt estimated and its output limit), 429 `insufficient_quota` with `Retry-After`
//!   until the day or month ends; then the host's room for one more open call ([`Open`]); then the requests per minute
//!   of the user's `LlmQuota` and of the client ([`usage::take_request`], per node) and the AT_LLM tarpit
//!   (`gateway:<alias>`), each 429. A refusal of the host's takes no count.
//! - A call runs on a thread of the host's own ([`Answer::Later`]), not a request worker; the endpoint's slots limit it
//!   as an agent's call. Each upstream request is one `LlmCall` of source `gateway` with the user and the client; when
//!   the model's usage did not come (a stream cut short), it is estimated and marked `usageEstimated`, and counts toward
//!   the quotas as any usage. A stream is read through the pump and written on as it comes, each write within the idle
//!   limit and the call's deadline; when the caller goes away or stops reading, the upstream request is dropped and the
//!   call is logged as canceled, so a stalled caller holds no endpoint slot. A stream that fails upstream ends with an
//!   error frame, not `[DONE]`. The model server's errors reach the caller as generic messages; the detail is in the log
//!   and in `LlmCall`.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use rust_decimal::Decimal;
use serde_json::{json, Map, Value as Json};

pub use super::a2a::{HttpRequest, Reply};
use super::conf::{GatewayConf, ProtocolId, ReasoningLevel};
use super::provider::{self, pump, sse, CancelToken, ErrorClass, ProviderError, ProviderEvent};
use super::registry::{Registry, Target};
use super::usage::{self, CallRecord, CallSource, Reserve, Usage};
use super::{decimal_of, flag_of, int_of, text_of};
use moqui_core::context::{Authz, ErrorKind, ExecutionContext, ExecutionContextFactory, Tarpit};
use moqui_core::entity::EntityFacade;
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;

mod local_chat;

const LLM_MODEL_ALIAS: &str = "moqui.llm.LlmModelAlias";
pub(crate) const LLM_API_CLIENT: &str = "moqui.llm.LlmApiClient";

/// The content log keeps at most this much of a stream.
const MAX_LOGGED_STREAM: usize = 1024 * 1024;

/// The output limit fields of the APIs, clamped to the model's `max-output`.
const OUTPUT_LIMITS: [&str; 3] = ["max_tokens", "max_completion_tokens", "max_output_tokens"];

/// How the host answers a call: a [`Reply`] now, or a reply or a stream from a thread of its own.
pub trait Respond {
    /// Answer with a whole reply.
    fn reply(&mut self, reply: Reply);
    /// Start a `200 text/event-stream`; false when the caller is gone.
    fn start(&mut self) -> bool;
    /// Write one piece of the stream by `deadline`; false when the caller is gone or did not take it in time.
    fn send(&mut self, text: &str, deadline: Instant) -> bool;
    /// Start a `200` body of `content_type` (audio) written a piece at a time with [`Respond::send_bytes`]; false when
    /// the caller is gone. The body ends when the call's work ends.
    fn start_bytes(&mut self, content_type: &str) -> bool;
    /// Write one piece of a body [`Respond::start_bytes`] started, by `deadline`; false as [`Respond::send`].
    fn send_bytes(&mut self, bytes: &[u8], deadline: Instant) -> bool;
    /// End a body [`Respond::start_bytes`] started as failed, so the caller sees it cut short (a chunked body without
    /// its last chunk, an HTTP/2 reset), never as whole audio.
    fn fail_bytes(&mut self);
    /// Set by the host when the caller goes away.
    fn gone(&self) -> CancelToken;
}

/// What the host holds for an open call (its count of open calls), dropped when the call ends.
pub type Held = Box<dyn Send>;

/// The host's room for one more open call of a user: what it holds, or its refusal (503 or 429).
pub type Open<'a> = &'a dyn Fn(&str) -> Result<Held, Reply>;

/// A call's work on the host's thread.
pub type Work = Box<dyn FnOnce(&mut dyn Respond) + Send>;

/// What the host does with a request.
pub enum Answer {
    Reply(Reply),
    /// `work` answers through its [`Respond`], on a thread of the host's own, which keeps `held` until it ends.
    Later {
        held: Held,
        work: Work,
    },
}

impl std::fmt::Debug for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Answer::Reply(reply) => f.debug_tuple("Reply").field(reply).finish(),
            Answer::Later { .. } => f.write_str("Later"),
        }
    }
}

/// An error in the OpenAI shape: `{"error": {"message", "type", "param", "code"}}`.
pub fn error(status: u16, kind: &str, code: Option<&str>, param: Option<&str>, message: &str) -> Reply {
    Reply::json(
        status,
        &json!({"error": {"message": message, "type": kind, "param": param, "code": code}}),
    )
}

fn invalid(param: Option<&str>, code: &str, message: &str) -> Reply {
    error(400, "invalid_request_error", Some(code), param, message)
}

fn too_many(code: &str, message: &str, seconds: u64) -> Reply {
    error(
        429,
        if code == "insufficient_quota" { code } else { "requests" },
        Some(code),
        None,
        message,
    )
    .with_header("retry-after", seconds.max(1).to_string())
}

/// The answer to a request with no `Authorization` header: 401 with `WWW-Authenticate`. The host gives it before it
/// reads the request's body, so an anonymous client is not given 16 MiB of the server's memory (SEC-AI-88).
#[must_use]
pub fn credentials_required() -> Reply {
    error(
        401,
        "invalid_request_error",
        Some("invalid_api_key"),
        None,
        "an API key is required: Authorization: Bearer <login key or app password>",
    )
    .with_header("www-authenticate", "Bearer realm=\"llm\", Basic realm=\"llm\"")
}

/// The answer to a request while the gateway is off (404).
#[must_use]
pub fn off() -> Reply {
    error(
        404,
        "invalid_request_error",
        Some("gateway_off"),
        None,
        "the LLM gateway is off",
    )
}

/// Whether the gateway is on: the `llm-facade` and its `gateway` are both enabled. The switch is read from the running
/// conf, so it changes while the server runs (plans/archive/Runtime-Config.md §3.8); the facade's is read once.
pub fn enabled(factory: &ExecutionContextFactory) -> bool {
    super::facade(factory).enabled() && factory.conf_flag("llm-facade/gateway", "enabled", false)
}

/// The APIs the gateway passes through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Chat,
    Responses,
    Embeddings,
    /// `POST /audio/transcriptions`, a multipart form ([`prepare_transcription`]).
    Transcriptions,
    /// `POST /audio/speech`: text in, audio out.
    Speech,
}

impl Kind {
    /// The request fields passed on; any other is refused.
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
        }
    }

    fn path(self) -> &'static str {
        match self {
            Kind::Chat => "/chat/completions",
            Kind::Responses => "/responses",
            Kind::Embeddings => "/embeddings",
            Kind::Transcriptions => "/audio/transcriptions",
            Kind::Speech => "/audio/speech",
        }
    }

    /// Whether an endpoint of `protocol` takes this API: embeddings and audio go to the `/v1/...` of an OpenAI-shaped
    /// server (a `chat-completions` or `responses` endpoint) or to the built-in engine; chat to an endpoint of its own
    /// API or to the built-in engine ([`local_chat`]).
    fn takes(self, protocol: ProtocolId) -> bool {
        match self {
            Kind::Chat => matches!(protocol, ProtocolId::ChatCompletions | ProtocolId::Local),
            Kind::Responses => matches!(protocol, ProtocolId::Responses | ProtocolId::Local),
            Kind::Embeddings | Kind::Transcriptions | Kind::Speech => matches!(
                protocol,
                ProtocolId::ChatCompletions | ProtocolId::Responses | ProtocolId::Local
            ),
        }
    }

    /// The fields whose text the model reads: the prompt, for the estimate of its tokens. A transcription's audio is
    /// not a prompt; its `prompt` is, and the text a speech call speaks.
    fn prompt_fields(self) -> &'static [&'static str] {
        match self {
            Kind::Chat => &["messages", "tools"],
            Kind::Responses => &["input", "instructions", "tools"],
            Kind::Embeddings | Kind::Speech => &["input"],
            Kind::Transcriptions => &["prompt"],
        }
    }
}

/// The most parts of a transcription form.
pub const MAX_FORM_PARTS: usize = 16;
/// The longest text field of a transcription form, in bytes.
pub const MAX_FORM_FIELD: usize = 4096;
/// The bytes of a transcription form's text fields (and part names) together.
pub const MAX_FORM_FIELDS: usize = 16 * 1024;
/// The audio types an OpenAI-shaped server takes (OpenAI's list); the built-in engine reads WAV and Ogg Opus only.
pub const UPSTREAM_AUDIO: &str = "flac, mp3, mp4, m4a, ogg, wav or webm";
/// About a token a kilobyte of audio, as [`crate::speech::transcribe`] estimates an endpoint's use.
const AUDIO_BYTES_PER_TOKEN: u64 = 1000;
/// Spoken audio is about 60 ms a character, at 24 kHz 16-bit about 2.9 KB: the reserve of a speech call's output.
const SPEECH_TOKENS_PER_CHAR: u64 = 3;

/// A transcription's audio: the file's bytes, the media type its first bytes show ([`audio_signature`]; only that
/// decides where it may go), and the type its part declared (for the log).
#[derive(Clone, PartialEq, Eq)]
pub struct Audio {
    pub bytes: Vec<u8>,
    pub media_type: Option<String>,
    pub declared: String,
}

impl std::fmt::Debug for Audio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Audio")
            .field("bytes", &self.bytes.len())
            .field("media_type", &self.media_type)
            .field("declared", &self.declared)
            .finish()
    }
}

impl Audio {
    /// The built-in engine reads it: a WAV or an Ogg file.
    fn local_readable(&self) -> bool {
        matches!(self.media_type.as_deref(), Some("audio/wav" | "audio/ogg"))
    }

    /// The tokens it is estimated at.
    fn tokens(&self) -> u64 {
        (self.bytes.len() as u64 / AUDIO_BYTES_PER_TOKEN).max(1)
    }
}

/// The media type of an audio file by its first bytes: WAV, Ogg, FLAC, MP3, WebM or MP4. A part's declared type is
/// not believed: a file with none of these signatures goes nowhere.
fn audio_signature(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        Some("audio/wav")
    } else if bytes.starts_with(b"OggS") {
        Some("audio/ogg")
    } else if bytes.starts_with(b"fLaC") {
        Some("audio/flac")
    } else if bytes.starts_with(b"ID3") || (bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] & 0xe0 == 0xe0) {
        Some("audio/mpeg")
    } else if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
        Some("audio/webm")
    } else if bytes.len() >= 8 && &bytes[4..8] == b"ftyp" {
        Some("audio/mp4")
    } else {
        None
    }
}

/// The file name extension sent upstream for a media type.
fn audio_extension(media_type: &str) -> &'static str {
    match media_type {
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => "wav",
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "m4a",
        "audio/webm" | "video/webm" => "webm",
        _ => "bin",
    }
}

/// A speech call's audio format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechFormat {
    /// 24 kHz mono 16-bit WAV (the default).
    Wav,
    /// 24 kHz mono 16-bit little-endian samples with no header, streamed from the built-in engine as it speaks.
    Pcm,
    /// Ogg Opus.
    Opus,
    /// Passed to an endpoint only (the built-in engine does not encode them).
    Mp3,
    Aac,
    Flac,
}

impl SpeechFormat {
    fn parse(value: Option<&Json>) -> Result<Self, Reply> {
        Ok(match value.and_then(Json::as_str) {
            None if value.is_none_or(Json::is_null) => SpeechFormat::Wav,
            Some("wav") => SpeechFormat::Wav,
            Some("pcm") => SpeechFormat::Pcm,
            Some("opus") => SpeechFormat::Opus,
            Some("mp3") => SpeechFormat::Mp3,
            Some("aac") => SpeechFormat::Aac,
            Some("flac") => SpeechFormat::Flac,
            _ => {
                return Err(invalid(
                    Some("response_format"),
                    "unsupported_value",
                    "response_format is wav (the default), pcm, opus, or for a model on an endpoint mp3, aac or flac",
                ))
            }
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SpeechFormat::Wav => "wav",
            SpeechFormat::Pcm => "pcm",
            SpeechFormat::Opus => "opus",
            SpeechFormat::Mp3 => "mp3",
            SpeechFormat::Aac => "aac",
            SpeechFormat::Flac => "flac",
        }
    }

    /// The formats the built-in engine's speech is given in.
    fn local(self) -> bool {
        matches!(self, SpeechFormat::Wav | SpeechFormat::Pcm | SpeechFormat::Opus)
    }

    pub fn content_type(self) -> &'static str {
        match self {
            SpeechFormat::Wav => "audio/wav",
            SpeechFormat::Pcm => "audio/pcm",
            SpeechFormat::Opus => "audio/ogg; codecs=opus",
            SpeechFormat::Mp3 => "audio/mpeg",
            SpeechFormat::Aac => "audio/aac",
            SpeechFormat::Flac => "audio/flac",
        }
    }
}

/// A transcription's answer format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextFormat {
    Json,
    Text,
    Verbose,
}

impl TextFormat {
    fn of(fields: &Map<String, Json>) -> Self {
        match fields.get("response_format").and_then(Json::as_str) {
            Some("text") => TextFormat::Text,
            Some("verbose_json") => TextFormat::Verbose,
            _ => TextFormat::Json,
        }
    }
}

/// A request's checked fields, before its alias is resolved.
#[derive(Clone, Debug, PartialEq)]
pub struct Prepared {
    pub kind: Kind,
    pub alias: String,
    pub stream: bool,
    /// The caller asked for the usage chunk of a Chat Completions stream.
    pub include_usage: bool,
    /// The reasoning level the request asks for (`reasoning_effort`, `reasoning.effort`).
    pub level: Option<ReasoningLevel>,
    /// The fields passed on, without `model`, `stream` and `stream_options`.
    pub fields: Map<String, Json>,
    /// The characters of the prompt's text (the strings of its messages or input, its instructions, and its tools).
    pub prompt_chars: usize,
    /// A transcription's audio.
    pub audio: Option<Audio>,
}

impl Prepared {
    /// The output limit the request asks for, at most the model's `max-output`; else the model's `max-output`, else 0.
    pub fn max_output(&self, target: &Target) -> u64 {
        let asked = OUTPUT_LIMITS
            .iter()
            .filter_map(|key| self.fields.get(*key).and_then(Json::as_u64))
            .max();
        let model = target.model.max_output.map(u64::from);
        match (asked, model) {
            (Some(asked), Some(model)) => asked.min(model),
            (asked, model) => asked.or(model).unwrap_or(0),
        }
    }

    /// The prompt's tokens, estimated as the model's calibration counts characters.
    pub fn prompt_tokens(&self, target: &Target) -> u64 {
        super::tokens::Estimator::for_model(&target.model).tokens_of_chars(self.prompt_chars)
    }

    /// The most the call may use: its prompt and its output limit, with their cost at the model's prices.
    pub fn reserve(&self, target: &Target) -> Reserve {
        let usage = Usage {
            input: self.prompt_tokens(target) + self.audio.as_ref().map_or(0, Audio::tokens),
            output: match self.kind {
                Kind::Embeddings => 0,
                Kind::Speech => speech_tokens(self.prompt_chars, &self.fields),
                _ => self.max_output(target),
            },
            ..Usage::default()
        };
        Reserve {
            tokens: usage.total(),
            cost: usage::cost(&target.model.prices, &usage).unwrap_or_default(),
        }
    }
}

/// The tokens of a speech call's audio estimated from its text: about 3 a character at speed 1, fewer when faster.
fn speech_tokens(chars: usize, fields: &Map<String, Json>) -> u64 {
    let speed = fields
        .get("speed")
        .and_then(Json::as_f64)
        .unwrap_or(1.0)
        .clamp(0.25, 4.0);
    ((chars as f64 * SPEECH_TOKENS_PER_CHAR as f64) / speed).ceil() as u64
}

/// The characters of the strings in `value`.
fn string_chars(value: &Json) -> usize {
    match value {
        Json::String(text) => text.chars().count(),
        Json::Array(items) => items.iter().map(string_chars).sum(),
        Json::Object(map) => map.values().map(string_chars).sum(),
        _ => 0,
    }
}

/// An OpenAI effort as a level: `minimal` is low, `xhigh` max.
fn level_of(effort: Option<&Json>) -> Option<ReasoningLevel> {
    match effort?.as_str()? {
        "minimal" => Some(ReasoningLevel::Low),
        "xhigh" => Some(ReasoningLevel::Max),
        other => ReasoningLevel::parse(other),
    }
}

/// Function tools only, each with a name: no tool runs on the server.
fn check_tools(kind: Kind, tools: &Json) -> Result<(), Reply> {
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
                    "tools[{at}] is of type {kind_of:?}: the gateway passes only function tools to the model, and runs no tool itself"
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

/// Check a request body for `kind`: a JSON object of allowlisted fields with a `model` and the content the API needs,
/// one choice (`n` 1), and output limits that are whole numbers.
///
/// # Errors
///
/// Returns the 400 reply naming what is wrong.
pub fn prepare(kind: Kind, body: &[u8]) -> Result<Prepared, Reply> {
    let body: Json = serde_json::from_slice(body)
        .map_err(|error| invalid(None, "invalid_json", &format!("the request body is not JSON: {error}")))?;
    let Json::Object(mut fields) = body else {
        return Err(invalid(None, "invalid_json", "the request body must be a JSON object"));
    };
    if let Some(field) = fields.keys().find(|key| !kind.fields().contains(&key.as_str())) {
        let why = match field.as_str() {
            "previous_response_id" | "conversation" | "background" | "prompt" => {
                " (the gateway sends store: false, so there is no stored response or conversation to refer to)"
            }
            _ => "",
        };
        return Err(invalid(
            Some(field),
            "unsupported_parameter",
            &format!("{field} is not passed through by the gateway{why}"),
        ));
    }
    let alias = match fields.remove("model") {
        Some(Json::String(alias)) if !alias.trim().is_empty() => alias.trim().to_string(),
        _ => {
            return Err(invalid(
                Some("model"),
                "missing_required_parameter",
                "model must name a model",
            ))
        }
    };
    let stream = match fields.remove("stream") {
        None | Some(Json::Null) => false,
        Some(Json::Bool(stream)) => stream,
        Some(_) => return Err(invalid(Some("stream"), "invalid_type", "stream must be true or false")),
    };
    if stream && kind == Kind::Embeddings {
        return Err(invalid(
            Some("stream"),
            "unsupported_parameter",
            "embeddings do not stream",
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
                    &format!("stream_options.{key} is not passed through by the gateway"),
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
            "the gateway makes one choice a call: n must be 1 (make more calls for more choices)",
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
                return Err(invalid(
                    Some("store"),
                    "invalid_value",
                    "the gateway sends store: false only",
                ));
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
        Kind::Embeddings => {
            if !fields
                .get("input")
                .is_some_and(|input| input.is_string() || input.is_array())
            {
                return Err(invalid(Some("input"), "invalid_value", "input must be text or a list"));
            }
        }
        Kind::Speech => check_speech(&fields)?,
        Kind::Transcriptions => {
            return Err(invalid(
                None,
                "invalid_value",
                "a transcription is a multipart/form-data request",
            ))
        }
    }
    if let Some(tools) = fields.get("tools") {
        check_tools(kind, tools)?;
    }
    let level = match kind {
        Kind::Chat => level_of(fields.get("reasoning_effort")),
        Kind::Responses => level_of(fields.get("reasoning").and_then(|reasoning| reasoning.get("effort"))),
        Kind::Embeddings | Kind::Transcriptions | Kind::Speech => None,
    };
    let prompt_chars = kind
        .prompt_fields()
        .iter()
        .filter_map(|key| Some((*key, fields.get(*key)?)))
        .map(|(key, value)| {
            if key == "tools" {
                value.to_string().len()
            } else {
                string_chars(value)
            }
        })
        .sum();
    Ok(Prepared {
        kind,
        alias,
        stream,
        include_usage,
        level,
        fields,
        prompt_chars,
        audio: None,
    })
}

/// A speech request's fields, held to `speak#Text`'s own limits: the text to speak (at most
/// [`crate::speak::MAX_TEXT_CHARS`] characters), a voice's name ([`crate::speak::plain_voice`]), a format and a speed
/// from 0.25 to 4.
fn check_speech(fields: &Map<String, Json>) -> Result<(), Reply> {
    let input = fields
        .get("input")
        .and_then(Json::as_str)
        .filter(|text| !text.trim().is_empty());
    let Some(input) = input else {
        return Err(invalid(
            Some("input"),
            "invalid_value",
            "input must be the text to speak",
        ));
    };
    let max = crate::speak::MAX_TEXT_CHARS;
    if input.chars().count() > max {
        return Err(invalid(
            Some("input"),
            "invalid_value",
            &format!("input is at most {max} characters"),
        ));
    }
    match fields.get("voice") {
        None | Some(Json::Null) => {}
        Some(Json::String(voice)) if crate::speak::plain_voice(voice) => {}
        Some(_) => {
            return Err(invalid(
                Some("voice"),
                "invalid_value",
                "voice must name a voice: 1 to 64 letters, digits, '.', '_' or '-'",
            ))
        }
    }
    SpeechFormat::parse(fields.get("response_format"))?;
    match fields.get("speed") {
        None | Some(Json::Null) => Ok(()),
        Some(speed) if speed.as_f64().is_some_and(|speed| (0.25..=4.0).contains(&speed)) => Ok(()),
        Some(_) => Err(invalid(
            Some("speed"),
            "invalid_value",
            "speed is a number from 0.25 to 4",
        )),
    }
}

/// The text fields of a transcription form, as JSON: `language` (a plain tag), `prompt`, `response_format` (`json`,
/// `text` or `verbose_json`), `temperature` (0 to 1) and `timestamp_granularities` (`segment`, `word`).
fn transcription_fields(form: &[(String, String)]) -> Result<Map<String, Json>, Reply> {
    let mut fields = Map::new();
    let mut granularities = Vec::new();
    for (name, value) in form {
        if name == "timestamp_granularities[]" {
            if !matches!(value.as_str(), "segment" | "word") {
                return Err(invalid(
                    Some(name),
                    "invalid_value",
                    "timestamp_granularities[] is segment or word",
                ));
            }
            granularities.push(Json::String(value.clone()));
            continue;
        }
        if fields.contains_key(name) {
            return Err(invalid(Some(name), "invalid_value", &format!("{name} is given twice")));
        }
        let value = value.trim();
        let checked = match name.as_str() {
            "language" if crate::speech::plain_language(value) => Json::String(value.to_string()),
            "language" => {
                return Err(invalid(
                    Some(name),
                    "invalid_value",
                    "language is a language tag such as en or pt-BR",
                ))
            }
            "response_format" if matches!(value, "json" | "text" | "verbose_json") => Json::String(value.to_string()),
            "response_format" => {
                return Err(invalid(
                    Some(name),
                    "unsupported_value",
                    "response_format is json (the default), text or verbose_json",
                ))
            }
            "temperature" => match value.parse::<f64>() {
                Ok(temperature) if (0.0..=1.0).contains(&temperature) => json!(temperature),
                _ => {
                    return Err(invalid(
                        Some(name),
                        "invalid_value",
                        "temperature is a number from 0 to 1",
                    ))
                }
            },
            "file" => {
                return Err(invalid(
                    Some(name),
                    "invalid_value",
                    "file must be a file part (an audio file), not a text field",
                ))
            }
            _ => Json::String(value.to_string()),
        };
        fields.insert(name.clone(), checked);
    }
    if !granularities.is_empty() {
        fields.insert("timestamp_granularities".to_string(), Json::Array(granularities));
    }
    Ok(fields)
}

/// The times `needle` is in `haystack`, counted up to `most`.
fn delimiters(haystack: &[u8], needle: &[u8], most: usize) -> usize {
    let Some((&first, _)) = needle.split_first() else {
        return 0;
    };
    let (mut found, mut at) = (0, 0);
    while found < most {
        let Some(offset) = haystack
            .get(at..)
            .and_then(|rest| rest.iter().position(|byte| *byte == first))
        else {
            break;
        };
        at += offset;
        if haystack[at..].starts_with(needle) {
            found += 1;
            at += needle.len();
        } else {
            at += 1;
        }
    }
    found
}

/// Check a transcription request: a `multipart/form-data` body (`content_type` its header) of at most
/// [`MAX_FORM_PARTS`] parts, its text fields of the allowlist ([`Kind::fields`]) each at most [`MAX_FORM_FIELD`] bytes
/// and together [`MAX_FORM_FIELDS`], a `model`, and one `file` part of at most `max_audio` bytes. The file's type is
/// checked against the model once its alias is resolved.
///
/// # Errors
///
/// The 400 reply naming what is wrong (413 for a file over `max_audio`).
pub fn prepare_transcription(content_type: Option<&str>, body: &[u8], max_audio: u64) -> Result<Prepared, Reply> {
    use moqui_core::web::multipart::{MultipartError, MultipartReader, Spool};
    let content_type = content_type.unwrap_or_default();
    if !content_type
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("multipart/form-data")
    {
        return Err(invalid(
            None,
            "invalid_value",
            "a transcription is a multipart/form-data request with the audio in its file part",
        ));
    }
    // all in memory (the host read the body whole, within its limit), with the form's own small limits on text
    let limits = Spool {
        dir: std::path::PathBuf::new(),
        memory_limit: usize::MAX,
        field_limit: MAX_FORM_FIELD,
        fields_total: MAX_FORM_FIELDS,
        memory_total: usize::MAX,
        max_total: u64::MAX,
    };
    // the parts counted before the parse, so a form of many parts is refused at once; the parse is fed a piece at a
    // time, so the reader's buffer stays small
    if let Some(boundary) = moqui_core::web::multipart::boundary_of(content_type) {
        if delimiters(body, format!("\r\n--{boundary}").as_bytes(), MAX_FORM_PARTS + 2) > MAX_FORM_PARTS + 1 {
            return Err(invalid(
                None,
                "invalid_value",
                &format!("the form has more than {MAX_FORM_PARTS} parts"),
            ));
        }
    }
    let parsed = MultipartReader::new(content_type, Some(limits))
        .and_then(|mut reader| {
            for piece in body.chunks(64 * 1024) {
                reader.feed(piece)?;
            }
            reader.finish()
        })
        .map_err(|problem| match problem {
            MultipartError::FieldTooLarge(name, limit) => invalid(
                Some(&name),
                "invalid_value",
                &format!("the form's text is over {limit} bytes at {name}"),
            ),
            MultipartError::TooManyParts => invalid(
                None,
                "invalid_value",
                &format!("the form has more than {MAX_FORM_PARTS} parts"),
            ),
            other => invalid(None, "invalid_multipart", &other.to_string()),
        })?;
    if parsed.fields.len() + parsed.files.len() > MAX_FORM_PARTS {
        return Err(invalid(
            None,
            "invalid_value",
            &format!("the form has more than {MAX_FORM_PARTS} parts"),
        ));
    }
    let allowed = Kind::Transcriptions.fields();
    let names = parsed
        .fields
        .iter()
        .map(|(name, _)| name.as_str())
        .chain(parsed.files.iter().map(|file| file.field_name.as_str()));
    for name in names {
        if !allowed.contains(&name) {
            let shown: String = name.chars().take(60).collect();
            return Err(invalid(
                Some(&shown),
                "unsupported_parameter",
                &format!("{shown} is not passed through by the gateway"),
            ));
        }
    }
    let mut files = parsed.files.iter().filter(|file| file.field_name == "file");
    let (Some(file), None) = (files.next(), files.next()) else {
        return Err(invalid(
            Some("file"),
            "invalid_value",
            "the form needs one file part named file: the audio",
        ));
    };
    if let Some(other) = parsed.files.iter().find(|file| file.field_name != "file") {
        return Err(invalid(
            Some(&other.field_name),
            "invalid_value",
            &format!("{} is a text field, not a file", other.field_name),
        ));
    }
    if file.size() > max_audio {
        return Err(error(
            413,
            "invalid_request_error",
            Some("file_too_large"),
            Some("file"),
            &format!("the audio is over {max_audio} bytes"),
        ));
    }
    if file.size() == 0 {
        return Err(invalid(Some("file"), "invalid_value", "the audio file is empty"));
    }
    let bytes = file
        .read_bytes()
        .map_err(|problem| invalid(Some("file"), "invalid_value", problem.message()))?;
    let mut fields = transcription_fields(&parsed.fields)?;
    let alias = match fields.remove("model") {
        Some(Json::String(alias)) if !alias.trim().is_empty() => alias.trim().to_string(),
        _ => {
            return Err(invalid(
                Some("model"),
                "missing_required_parameter",
                "model must name a model",
            ))
        }
    };
    let prompt_chars = fields.get("prompt").map_or(0, string_chars);
    let media_type = audio_signature(&bytes).map(str::to_string);
    let declared: String = file.content_type.chars().take(100).collect();
    Ok(Prepared {
        kind: Kind::Transcriptions,
        alias,
        stream: false,
        include_usage: false,
        level: None,
        fields,
        prompt_chars,
        audio: Some(Audio {
            bytes,
            media_type,
            declared,
        }),
    })
}

/// The body sent upstream: the request's fields with the model's `api-config` and its patch for `level` merged over
/// them ([`provider::apply_model_patches`], which keeps the content fields as they are), the output limits clamped to
/// the model's `max-output`, `model` the provider's name, and the stream settings.
pub fn upstream_body(prepared: &Prepared, target: &Target, level: Option<ReasoningLevel>) -> Json {
    let mut body = Json::Object(prepared.fields.clone());
    provider::apply_model_patches(&mut body, target, level);
    let Json::Object(mut body) = body else {
        return Json::Null;
    };
    if let Some(max) = target.model.max_output.map(u64::from) {
        for key in OUTPUT_LIMITS {
            if body.get(key).and_then(Json::as_u64).is_some_and(|limit| limit > max) {
                body.insert(key.to_string(), json!(max));
            }
        }
    }
    body.insert("model".to_string(), Json::String(target.model.name.clone()));
    match prepared.kind {
        Kind::Chat => {
            body.insert("stream".to_string(), Json::Bool(prepared.stream));
            // the gateway's own, whatever a patch says: the usage of a stream must come
            if prepared.stream {
                body.insert("stream_options".to_string(), json!({"include_usage": true}));
            } else {
                body.remove("stream_options");
            }
        }
        Kind::Responses => {
            body.insert("stream".to_string(), Json::Bool(prepared.stream));
            body.insert("store".to_string(), Json::Bool(false));
        }
        Kind::Embeddings | Kind::Transcriptions | Kind::Speech => {}
    }
    Json::Object(body)
}

/// A model name the gateway answers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alias {
    pub name: String,
    pub model: Option<String>,
    pub feature: Option<String>,
    pub description: Option<String>,
}

/// The aliases in effect: the conf's, with the `LlmModelAlias` rows over them by name (a disabled row turns one off). A
/// row with neither a model nor a feature is logged and left out.
pub fn aliases(conf: &GatewayConf, facade: &EntityFacade) -> Vec<Alias> {
    let mut out: Vec<Alias> = conf
        .aliases
        .iter()
        .map(|alias| Alias {
            name: alias.name.clone(),
            model: alias.model.clone(),
            feature: alias.feature.clone(),
            description: alias.description.clone(),
        })
        .collect();
    let rows = facade
        .find(LLM_MODEL_ALIAS)
        .and_then(|find| find.use_cache(true).disable_authz().list());
    match rows {
        Ok(rows) => {
            for row in rows.iter() {
                let Some(name) = text_of(row, "alias") else {
                    continue;
                };
                out.retain(|alias| alias.name != name);
                if flag_of(row, "disabled") == Some(true) {
                    continue;
                }
                let (model, feature) = (text_of(row, "modelId"), text_of(row, "featureId"));
                if model.is_none() && feature.is_none() {
                    tracing::error!("LlmModelAlias {name} names neither a model nor a feature; it is left out");
                    continue;
                }
                out.push(Alias {
                    name,
                    model,
                    feature,
                    description: text_of(row, "description"),
                });
            }
        }
        Err(error) => {
            tracing::error!("the LlmModelAlias rows could not be read, so only the conf's aliases apply: {error}")
        }
    }
    out.sort_by(|left, right| left.name.cmp(&right.name));
    out
}

impl Alias {
    /// Where a call to this alias goes, and the reasoning level of its feature's binding.
    ///
    /// # Errors
    ///
    /// Returns why the model or the feature cannot take a call.
    pub fn target(&self, registry: &Registry) -> Result<(Target, Option<ReasoningLevel>), Error> {
        match (&self.model, &self.feature) {
            (Some(model), _) => Ok((registry.resolve_model(model, ReasoningLevel::None)?, None)),
            (None, Some(feature)) => {
                let target = registry.resolve_feature(feature)?;
                let level = target.reasoning;
                Ok((target, Some(level)))
            }
            (None, None) => Err(Error::new(format!("alias {} names no model", self.name))),
        }
    }
}

/// An `LlmApiClient` a call came through.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Client {
    pub client_id: String,
    /// Empty is every alias the user may use.
    pub aliases: Vec<String>,
    pub daily_tokens: Option<u64>,
    pub daily_cost: Option<Decimal>,
    pub requests_per_minute: Option<u32>,
}

impl Client {
    fn allows(&self, alias: &str) -> bool {
        self.aliases.is_empty() || self.aliases.iter().any(|allowed| allowed == alias)
    }
}

/// A request's user, authenticated, and its client.
#[derive(Clone, Debug)]
pub struct Caller {
    pub user_id: String,
    pub client: Option<Client>,
}

impl Caller {
    fn allows(&self, alias: &str) -> bool {
        self.client.as_ref().is_none_or(|client| client.allows(alias))
    }
}

/// The credential a request logged in with, as an `LlmApiClient` names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Credential {
    /// The hash of a login key, as `UserLoginKey.loginKey` stores it.
    LoginKey(String),
    AppPassword(String),
}

/// The id and the username of the owner of an app password, by its hash.
pub(crate) fn app_password_owner(facade: &EntityFacade, password: &str) -> Option<(String, String)> {
    let hashed = moqui_core::user::hash_login_key(&moqui_core::user::app_password_key(password)).ok()?;
    let row = facade
        .find("moqui.security.UserAppPassword")
        .ok()?
        .eq("passwordHash", Value::string(&hashed))
        .disable_authz()
        .one()
        .ok()??;
    let user = facade
        .find("moqui.security.UserAccount")
        .ok()?
        .eq("userId", Value::string(text_of(&row, "userId")?))
        .disable_authz()
        .one()
        .ok()??;
    Some((text_of(&row, "appPasswordId")?, text_of(&user, "username")?))
}

/// Log in with `password` as an app password; its id when that worked.
fn login_app_password(facade: &EntityFacade, username: Option<&str>, password: &str) -> Option<Credential> {
    match app_password_owner(facade, password) {
        Some((id, owner)) if username.is_none_or(|username| username.eq_ignore_ascii_case(&owner)) => {
            moqui_core::user::login_app_password(&owner, password, "ai")
                .ok()
                .map(|()| Credential::AppPassword(id))
        }
        _ => {
            moqui_core::web::note_auth_failure();
            None
        }
    }
}

/// An account's login key, or one made for the gateway alone (`UserLoginKey.scope` `gateway`).
fn login_key(key: &str) -> Option<Credential> {
    moqui_core::user::login_user_key_for(key, "gateway").ok()?;
    moqui_core::user::hash_login_key(key).ok().map(Credential::LoginKey)
}

/// Log the request's user in from its headers, and find its client.
///
/// # Errors
///
/// Returns the reply to send: 401 (with `WWW-Authenticate`) without valid credentials, 403 over plain HTTP, without
/// `LlmGatewayUse`, for an app password no `LlmApiClient` of the gateway names, or (with `require-client`) an
/// account's login key none names.
pub fn authenticate(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    request: &HttpRequest,
) -> Result<Caller, Reply> {
    let conf = super::facade(factory).conf().gateway.clone();
    let unauthorized = |message: &str| {
        error(401, "invalid_request_error", Some("invalid_api_key"), None, message)
            .with_header("www-authenticate", "Bearer realm=\"llm\", Basic realm=\"llm\"")
    };
    let Some(authorization) = request
        .header("authorization")
        .map(str::trim)
        .filter(|text| !text.is_empty())
    else {
        return Err(credentials_required());
    };
    if !request.secure {
        return Err(error(
            403,
            "permission_error",
            Some("insecure_transport"),
            None,
            "credentials over plain HTTP are refused; use HTTPS",
        ));
    }
    let credential = moqui_core::user::with_client_ip(&request.client_ip, || {
        if let Some(token) = authorization
            .strip_prefix("Bearer ")
            .or_else(|| authorization.strip_prefix("bearer "))
            .map(str::trim)
        {
            return if moqui_core::user::looks_like_app_password(token) {
                login_app_password(facade, None, token)
            } else {
                login_key(token)
            };
        }
        let (username, password) = moqui_core::web::basic_credentials(authorization)?;
        if moqui_core::user::looks_like_app_password(&password) {
            return login_app_password(facade, Some(&username), &password);
        }
        // a login key as the password, as git hosts take personal access tokens; never the account password
        if password.len() == 40 {
            let credential = login_key(&password)?;
            let user = moqui_core::user::current_username().ok().flatten().unwrap_or_default();
            if username.is_empty() || user.eq_ignore_ascii_case(&username) {
                return Some(credential);
            }
            let _ = moqui_core::user::logout();
        }
        None
    });
    let user_id = moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty());
    let (Some(credential), Some(user_id)) = (credential, user_id) else {
        return Err(unauthorized("the API key is not valid"));
    };
    if !moqui_core::user::has_permission("LlmGatewayUse").unwrap_or(false) {
        return Err(error(
            403,
            "permission_error",
            Some("permission_denied"),
            None,
            "this needs the LlmGatewayUse permission",
        ));
    }
    let client = client_of(facade, &credential, &user_id)
        .map_err(|message| error(403, "permission_error", Some("client_not_allowed"), None, &message))?;
    if client.is_none() {
        if matches!(credential, Credential::AppPassword(_)) {
            return Err(error(
                403,
                "permission_error",
                Some("client_required"),
                None,
                "an app password opens the gateway only when an LlmApiClient with the gateway scope names it",
            ));
        }
        // a key made for the gateway alone is its own client: its user made it for this, it opens nothing else, and the
        // user's own limits apply; require-client is for the account's key, which opens everything
        let scoped = moqui_core::user::login_key_kind() == Some(moqui_core::user::LoginKeyKind::Scoped);
        if conf.require_client && !scoped {
            return Err(error(
                403,
                "permission_error",
                Some("client_required"),
                None,
                "this key is not one an LlmApiClient with the gateway scope names (the gateway's require-client is on)",
            ));
        }
    }
    Ok(Caller { user_id, client })
}

/// The comma list of a field.
pub(crate) fn list_of(row: &moqui_core::entity::EntityValue, field: &str) -> Vec<String> {
    text_of(row, field)
        .map(|text| {
            text.split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn has_gateway_scope(row: &moqui_core::entity::EntityValue) -> bool {
    list_of(row, "scopes").iter().any(|scope| scope == "gateway")
}

/// The `LlmApiClient` of `credential` with the `gateway` scope, when one names it; its use is noted at most once a
/// minute. Rows of the credential for other scopes (A2A, MCP) are not the gateway's.
///
/// # Errors
///
/// Returns why the client may not use the gateway: disabled, another user's, rows of the credential with no gateway
/// scope, or two with it (ambiguous, which `store#LlmApiClient` refuses to make).
fn client_of(facade: &EntityFacade, credential: &Credential, user_id: &str) -> Result<Option<Client>, String> {
    let (field, value) = match credential {
        Credential::LoginKey(hash) => ("loginKey", hash),
        Credential::AppPassword(id) => ("appPasswordId", id),
    };
    let rows = facade
        .find(LLM_API_CLIENT)
        .and_then(|find| find.eq(field, Value::string(value)).disable_authz().list())
        .map_err(|error| {
            tracing::error!("the LlmApiClient of a gateway call could not be read: {error}");
            "the client could not be read".to_string()
        })?;
    let gateway: Vec<&moqui_core::entity::EntityValue> = rows.iter().filter(|row| has_gateway_scope(row)).collect();
    let row = match gateway.as_slice() {
        [] if rows.iter().next().is_some() => {
            return Err("the LlmApiClient of this key does not have the gateway scope".to_string())
        }
        [] => return Ok(None),
        [row] => (*row).clone(),
        _ => {
            let ids: Vec<String> = gateway.iter().filter_map(|row| text_of(row, "clientId")).collect();
            tracing::error!(
                "LlmApiClient rows {} name the same credential with the gateway scope; the call is refused",
                ids.join(", ")
            );
            return Err("more than one LlmApiClient with the gateway scope names this key".to_string());
        }
    };
    let client_id = text_of(&row, "clientId").unwrap_or_default();
    if flag_of(&row, "disabled") == Some(true) {
        return Err(format!("client {client_id} is disabled"));
    }
    if text_of(&row, "userId").is_some_and(|owner| owner != user_id) {
        return Err(format!("client {client_id} is another user's"));
    }
    note_use(facade, &row);
    Ok(Some(Client {
        aliases: list_of(&row, "allowedAliases"),
        daily_tokens: int_of(&row, "dailyTokens")
            .and_then(|n| u64::try_from(n).ok())
            .filter(|n| *n > 0),
        daily_cost: decimal_of(&row, "dailyCost").filter(|cost| !cost.is_zero()),
        requests_per_minute: int_of(&row, "requestsPerMinute")
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0),
        client_id,
    }))
}

/// Note a client's use, at most once a minute; a write that fails is logged and the call goes on.
pub(crate) fn note_use(facade: &EntityFacade, row: &moqui_core::entity::EntityValue) {
    let client_id = text_of(row, "clientId").unwrap_or_default();
    let now = jiff::Timestamp::now().as_millisecond();
    let used = row
        .get("lastUsedDate")
        .and_then(super::millis_of)
        .is_some_and(|used| now - used < 60_000);
    if used {
        return;
    }
    let noted = facade.make_value(LLM_API_CLIENT).and_then(|mut update| {
        update.set("clientId", Value::string(&client_id));
        update.set("lastUsedDate", moqui_core::user::stamp_value(now));
        facade.transactions_for(LLM_API_CLIENT)?.run(
            moqui_core::transaction::TransactionAttribute::ForceNew,
            None,
            || update.update(facade),
        )
    });
    if let Err(error) = noted {
        tracing::warn!("client {client_id}: last use not written: {error}");
    }
}

/// The routes under `/llm/v1`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Route {
    Models,
    Model(String),
    Call(Kind),
}

fn route(method: &str, path: &str) -> Result<Route, Reply> {
    let path = path.trim_end_matches('/');
    let (route, allowed) = match path {
        "/models" => (Route::Models, "GET"),
        "/chat/completions" => (Route::Call(Kind::Chat), "POST"),
        "/responses" => (Route::Call(Kind::Responses), "POST"),
        "/embeddings" => (Route::Call(Kind::Embeddings), "POST"),
        "/audio/transcriptions" => (Route::Call(Kind::Transcriptions), "POST"),
        "/audio/speech" => (Route::Call(Kind::Speech), "POST"),
        _ => match path
            .strip_prefix("/models/")
            .filter(|id| !id.is_empty() && !id.contains('/'))
        {
            Some(id) => (Route::Model(id.to_string()), "GET"),
            None => {
                return Err(error(
                    404,
                    "invalid_request_error",
                    Some("unknown_url"),
                    None,
                    &format!(
                        "the gateway has no {path:?}; it serves /models, /chat/completions, /responses, /embeddings, /audio/transcriptions and /audio/speech"
                    ),
                ))
            }
        },
    };
    if !method.eq_ignore_ascii_case(allowed) {
        return Err(error(
            405,
            "invalid_request_error",
            Some("method_not_allowed"),
            None,
            &format!("use {allowed}"),
        )
        .with_header("allow", allowed));
    }
    Ok(route)
}

/// Serve a request under `/llm/v1` (`request.path` is the rest) on a request worker: authenticate it, check it, take
/// the host's room for it (`open`), and hand the model call to the host. 404 while the gateway is off.
/// Whether the request's credentials open the gateway, its body not read yet: the head of a request whose body may be
/// larger than a host reads before it knows the caller (SEC-AI-88). The login ends here; [`serve`] makes its own.
///
/// # Errors
///
/// The reply [`serve`] would send for these credentials (off, 401, 403).
pub fn authenticate_head(factory: &Arc<ExecutionContextFactory>, request: &HttpRequest) -> Result<(), Reply> {
    if !enabled(factory) {
        return Err(off());
    }
    let facade = super::run::facade_of(factory).map_err(|error| internal(&error, "a request"))?;
    let caller = authenticate(factory, &facade, request);
    let _ = moqui_core::user::logout_local();
    caller.map(drop)
}

pub fn serve(factory: &Arc<ExecutionContextFactory>, request: &HttpRequest, open: Open<'_>) -> Answer {
    if !enabled(factory) {
        return Answer::Reply(off());
    }
    let route = match route(&request.method, &request.path) {
        Ok(route) => route,
        Err(reply) => return Answer::Reply(reply),
    };
    let facade = match super::run::facade_of(factory) {
        Ok(facade) => facade,
        Err(error) => return Answer::Reply(internal(&error, "a request")),
    };
    let caller = match authenticate(factory, &facade, request) {
        Ok(caller) => caller,
        Err(reply) => return Answer::Reply(reply),
    };
    let llm = super::facade(factory);
    let registry = llm.registry(&facade);
    let usable = |alias: &Alias| caller.allows(&alias.name) && alias.target(&registry).is_ok();
    match route {
        Route::Models => {
            let data: Vec<Json> = aliases(&llm.conf().gateway, &facade)
                .iter()
                .filter(|alias| usable(alias))
                .map(|alias| model_json(alias, &registry))
                .collect();
            Answer::Reply(Reply::json(200, &json!({"object": "list", "data": data})))
        }
        Route::Model(id) => match aliases(&llm.conf().gateway, &facade)
            .iter()
            .find(|alias| alias.name == id && usable(alias))
        {
            Some(alias) => Answer::Reply(Reply::json(200, &model_json(alias, &registry))),
            None => Answer::Reply(not_found(&id)),
        },
        Route::Call(kind) => match call(factory, &facade, &registry, &caller, kind, request, open) {
            Ok(answer) | Err(answer) => answer,
        },
    }
}

/// The first url of a content part in `fields` that is not inline: the value of a `url`, `image_url` or `file_url`
/// key (a string, or an object's `url`) that does not start with `data:`. Walked with a stack of its own.
fn remote_content_url(fields: &Map<String, Json>) -> Option<String> {
    let mut pending: Vec<&Json> = fields.values().collect();
    while let Some(value) = pending.pop() {
        match value {
            Json::Object(object) => {
                for (key, inner) in object {
                    if matches!(key.as_str(), "url" | "image_url" | "file_url") {
                        if let Json::String(url) = inner {
                            if !url.trim_start().to_ascii_lowercase().starts_with("data:") {
                                return Some(url.clone());
                            }
                        }
                    }
                    pending.push(inner);
                }
            }
            Json::Array(items) => pending.extend(items),
            _ => {}
        }
    }
    None
}

/// A model of `/models`; a chat model on the built-in engine with its `context_length` when it is known without loading
/// the model ([`local_chat::known_context`]).
fn model_json(alias: &Alias, registry: &Registry) -> Json {
    let mut model = json!({"id": alias.name, "object": "model", "created": 0, "owned_by": "moqui"});
    if let Ok((target, _)) = alias.target(registry) {
        let chat = crate::local::is_local(&target)
            && crate::local::engine_for(&target.model)
                .ok()
                .and_then(|engine| engine.mode(&target.model))
                .as_deref()
                == Some("chat");
        if let Some(context) = local_chat::known_context(&target).filter(|_| chat) {
            model["context_length"] = json!(context);
        }
    }
    model
}

fn not_found(alias: &str) -> Reply {
    error(
        404,
        "invalid_request_error",
        Some("model_not_found"),
        Some("model"),
        &format!("The model `{alias}` does not exist or you do not have access to it."),
    )
}

fn internal(error: &Error, what: &str) -> Reply {
    tracing::error!("the LLM gateway's {what} failed: {error}");
    self::error(500, "server_error", None, None, "Internal error")
}

/// Check a call and admit it: the alias, the API its endpoint takes, the quotas with the call's reserve, the host's
/// room, the request rates and the tarpit.
fn call(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    registry: &Registry,
    caller: &Caller,
    kind: Kind,
    request: &HttpRequest,
    open: Open<'_>,
) -> Result<Answer, Answer> {
    let llm = super::facade(factory);
    let mut prepared = match kind {
        Kind::Transcriptions => prepare_transcription(
            request.header("content-type"),
            &request.body,
            llm.conf().assist.max_audio_bytes,
        ),
        _ => prepare(kind, &request.body),
    }
    .map_err(Answer::Reply)?;
    let alias = aliases(&llm.conf().gateway, facade)
        .into_iter()
        .find(|alias| alias.name == prepared.alias && caller.allows(&alias.name))
        .ok_or_else(|| Answer::Reply(not_found(&prepared.alias)))?;
    let (target, bound_level) = alias.target(registry).map_err(|problem| {
        tracing::warn!("gateway alias {} cannot take a call: {problem}", alias.name);
        Answer::Reply(not_found(&prepared.alias))
    })?;
    if !kind.takes(target.endpoint.protocol) {
        return Err(Answer::Reply(invalid(
            Some("model"),
            "unsupported_model",
            &format!(
                "model {} is on a {} endpoint, which does not take {}",
                alias.name,
                target.endpoint.protocol.as_str(),
                kind.path()
            ),
        )));
    }
    check_audio(&prepared, &target, &alias.name).map_err(Answer::Reply)?;
    // a model server on the private network that fetches a content part's url would fetch it from there for the caller:
    // only inline (data:) content goes to one (SEC-AI-100)
    if target.endpoint.local || target.endpoint.allow_private_network {
        if let Some(url) = remote_content_url(&prepared.fields) {
            return Err(Answer::Reply(invalid(
                Some("messages"),
                "unsupported_content",
                &format!(
                    "model {} is on a private network: a content part may be inline (data:) only, not {}",
                    alias.name,
                    url.chars().take(100).collect::<String>()
                ),
            )));
        }
    }
    // a chat on the built-in engine: read here, so what it does not take is refused before the call is admitted, with
    // its output limit (at most the model's context) the reserve's
    let local_ask = if crate::local::is_local(&target) && matches!(kind, Kind::Chat | Kind::Responses) {
        if !local_chat::is_chat_model(&target) {
            return Err(Answer::Reply(invalid(
                Some("model"),
                "unsupported_model",
                &format!("model {} is on the built-in engine and is not a chat model", alias.name),
            )));
        }
        let mut ask = match kind {
            Kind::Chat => local_chat::read_chat(&prepared.fields, prepared.prompt_chars),
            _ => local_chat::read_responses(&prepared.fields, prepared.prompt_chars),
        }
        .map_err(Answer::Reply)?;
        let asked = OUTPUT_LIMITS
            .iter()
            .filter_map(|key| prepared.fields.get(*key).and_then(Json::as_u64))
            .max();
        ask.max_tokens = local_chat::output_limit(asked, &target, local_chat::known_context(&target));
        ask.thinking = local_chat::thinking(prepared.level, bound_level, &target);
        for key in OUTPUT_LIMITS {
            prepared.fields.remove(key);
        }
        let key = if kind == Kind::Chat {
            "max_tokens"
        } else {
            "max_output_tokens"
        };
        prepared.fields.insert(key.to_string(), json!(ask.max_tokens));
        Some(ask)
    } else {
        None
    };
    // the reservation lasts the call's time and a minute more, should this node stop before the call ends
    let ttl = Duration::from_secs(llm.conf().gateway.timeout.max(1) + 60);
    let held = admit(
        facade,
        &llm.conf().limits,
        caller,
        &alias.name,
        &prepared.reserve(&target),
        ttl,
        open,
    )
    .map_err(Answer::Reply)?;
    let level = prepared.level.or(bound_level);
    let factory = Arc::clone(factory);
    let caller = caller.clone();
    let timeout = Duration::from_secs(llm.conf().gateway.timeout.max(1));
    Ok(Answer::Later {
        held,
        work: Box::new(move |respond: &mut dyn Respond| {
            let context = factory.new_context();
            let _entered = context.enter();
            let _authz = context.disable_authz();
            match super::run::facade_of(&factory) {
                Ok(facade) => {
                    let llm = super::facade(&factory);
                    let upstream = Upstream {
                        llm: &llm,
                        facade: &facade,
                        caller: &caller,
                        target: &target,
                        prepared: &prepared,
                        level,
                        timeout,
                        local: local_ask.as_ref(),
                        opened: crate::local::Opened::default(),
                    };
                    upstream.run(respond);
                }
                Err(error) => respond.reply(internal(&error, "call")),
            }
        }),
    })
}

/// What the model's place takes of an audio call: the built-in engine reads WAV or Ogg Opus and speaks WAV, PCM or Ogg
/// Opus; an OpenAI-shaped server takes the audio types of [`UPSTREAM_AUDIO`] (a file of another type is refused here,
/// so nothing is sent that it could not read) and gives every format of [`SpeechFormat`].
fn check_audio(prepared: &Prepared, target: &Target, alias: &str) -> Result<(), Reply> {
    let local = crate::local::is_local(target);
    match prepared.kind {
        Kind::Transcriptions => {
            let Some(audio) = &prepared.audio else {
                return Err(invalid(Some("file"), "invalid_value", "there is no audio"));
            };
            if local && !audio.local_readable() {
                return Err(invalid(
                    Some("file"),
                    "invalid_value",
                    &format!("model {alias} is on the built-in engine, which reads WAV or Ogg Opus audio"),
                ));
            }
            if !local
                && audio
                    .media_type
                    .as_deref()
                    .is_none_or(|kind| audio_extension(kind) == "bin")
            {
                return Err(invalid(
                    Some("file"),
                    "invalid_value",
                    &format!("the file is not audio of a type model {alias} takes: {UPSTREAM_AUDIO}"),
                ));
            }
            Ok(())
        }
        Kind::Speech => {
            let format = SpeechFormat::parse(prepared.fields.get("response_format"))?;
            if local && !format.local() {
                return Err(invalid(
                    Some("response_format"),
                    "unsupported_value",
                    &format!(
                        "model {alias} is on the built-in engine, which speaks wav, pcm or opus, not {}",
                        format.as_str()
                    ),
                ));
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The quotas of the user and the client with what the call may use at most (`reserve`), admitted and reserved for
/// `ttl` under their lock rows (`usage::admit`), then the host's room (`open`), then the requests per minute of both
/// and the tarpit, which count only a call the host has room for. What is held keeps the reservation until the call
/// ends, its `LlmCall` row written.
fn admit(
    facade: &EntityFacade,
    limits: &super::conf::LimitsConf,
    caller: &Caller,
    alias: &str,
    reserve: &Reserve,
    ttl: Duration,
    open: Open<'_>,
) -> Result<Held, Reply> {
    let now = jiff::Timestamp::now().as_millisecond();
    let failed = |error: &Error| internal(error, "quota check");
    let client = caller.client.as_ref().map(|client| usage::ClientLimit {
        client_id: client.client_id.clone(),
        daily_tokens: client.daily_tokens,
        daily_cost: client.daily_cost,
    });
    let admission = usage::Admission {
        user_id: Some(&caller.user_id),
        scope: "gateway",
        client: client.as_ref(),
        reserve: reserve.clone(),
        ttl,
    };
    let reservation = match usage::admit(facade, limits, &admission, now).map_err(|error| failed(&error))? {
        Ok(reservation) => reservation,
        Err(refusal) => {
            let seconds = usage::seconds_until_reset(&refusal.limit, now).unwrap_or(3600);
            let whose = if refusal.client {
                "the client's daily limit"
            } else {
                "the LLM quota"
            };
            return Err(too_many(
                "insufficient_quota",
                &format!("{whose} does not allow the call: {}", refusal.reason),
                seconds,
            ));
        }
    };
    let held: Held = Box::new((open(&caller.user_id)?, reservation));
    let user_rate = usage::quota_limits(facade, limits, &caller.user_id, "gateway")
        .map(|limits| usage::requests_per_minute(&limits))
        .map_err(|error| failed(&error))?;
    let rates = [
        user_rate.map(|rate| (format!("user:{}", caller.user_id), rate, "your")),
        caller.client.as_ref().and_then(|client| {
            client
                .requests_per_minute
                .map(|rate| (format!("client:{}", client.client_id), rate, "this client's"))
        }),
    ];
    for (key, rate, whose) in rates.into_iter().flatten() {
        if let Err(seconds) = usage::take_request(&key, rate, now) {
            return Err(too_many(
                "rate_limit_exceeded",
                &format!("{whose} limit of {rate} requests per minute is reached; try again in {seconds} s"),
                seconds,
            ));
        }
    }
    count_gateway_hit(alias).map_err(|error| match ErrorKind::of(&error) {
        ErrorKind::Tarpit => too_many(
            "rate_limit_exceeded",
            "too many gateway requests; try again later",
            super::a2a::retry_after_of(&error).unwrap_or(60),
        ),
        _ => internal(&error, "tarpit check"),
    })?;
    Ok(held)
}

/// Count a gateway request of `alias` against the user's AT_LLM tarpit (`gateway:<alias>`).
///
/// # Errors
///
/// Returns the tarpit's refusal ([`ErrorKind::Tarpit`], with `retry_after`).
pub fn count_gateway_hit(alias: &str) -> Result<(), Error> {
    let name = format!("gateway:{alias}");
    ExecutionContext::with_current(|ec| -> Result<(), Error> {
        ec.push_checked("AT_LLM", &name, "view", Authz::NotRequired, Tarpit::Count, None)?;
        let _ = ec.pop();
        Ok(())
    })
    .unwrap_or(Ok(()))
}

/// An embeddings request to a model on the built-in engine, within `call`: the vectors of the body's `input` (a text or
/// a list of texts; token arrays are refused) as the OpenAI list, `model` the provider name, its usage estimated. A
/// `dimensions` other than the model's own is refused (the engine does not shorten vectors); `encoding_format`
/// `base64` gives each vector as base64 of its little-endian 32-bit floats, as OpenAI does.
///
/// # Errors
///
/// A bad request for input that is not text, dimensions the model does not give or an unknown encoding, else the
/// engine's error.
pub(crate) fn local_embeddings(
    target: &Target,
    body: &Json,
    call: &crate::local::Call<'_>,
) -> Result<Json, ProviderError> {
    let refused = |message: String| ProviderError::new(ErrorClass::BadRequest, message);
    let base64 = match body.get("encoding_format").and_then(Json::as_str) {
        None | Some("float") => false,
        Some("base64") => true,
        Some(other) => return Err(refused(format!("encoding_format {other} is not float or base64"))),
    };
    let texts: Vec<String> = match body.get("input") {
        Some(Json::String(text)) => vec![text.clone()],
        Some(Json::Array(items)) if !items.is_empty() => items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect::<Option<Vec<String>>>()
            .ok_or_else(|| {
                refused("the built-in engine embeds text: input is a string or a list of strings".to_string())
            })?,
        _ => return Err(refused("input is a string or a list of strings".to_string())),
    };
    let (vectors, used) = super::embed::embed_local(target, &texts, call)?;
    let size = vectors.first().map_or(0, Vec::len);
    if let Some(asked) = body.get("dimensions").filter(|value| !value.is_null()) {
        if asked.as_u64() != Some(size as u64) {
            return Err(refused(format!(
                "model {} gives vectors of {size} dimensions and does not shorten them; dimensions {asked} is refused",
                target.model.name
            )));
        }
    }
    let data: Vec<Json> = vectors
        .into_iter()
        .enumerate()
        .map(|(index, vector)| {
            let embedding = if base64 {
                use base64::Engine as _;
                let bytes: Vec<u8> = vector.iter().flat_map(|value| value.to_le_bytes()).collect();
                Json::String(base64::engine::general_purpose::STANDARD.encode(bytes))
            } else {
                json!(vector)
            };
            json!({"object": "embedding", "index": index, "embedding": embedding})
        })
        .collect();
    Ok(json!({
        "object": "list",
        "data": data,
        "model": target.model.name,
        "usage": {"prompt_tokens": used.input, "total_tokens": used.input},
    }))
}

/// A model server's error as the caller gets it, with a generic message (the detail, which may name the internal
/// endpoint, is logged here and kept in `LlmCall`): its status for a request it refused, 429 for its rate limits, 502
/// or 504 for what failed on the way (its refusal of the central key included, which the caller cannot fix).
fn upstream_error(error: &ProviderError, model_id: &str) -> Reply {
    tracing::warn!(
        "the gateway call to model {model_id} failed: {}",
        usage::redact(&error.to_string(), &[])
    );
    let (status, kind, code, message): (u16, &str, &str, String) = match error.class {
        ErrorClass::RateLimited | ErrorClass::Quota => (
            429,
            "requests",
            "rate_limit_exceeded",
            "the model server is rate limited; try again later".to_string(),
        ),
        ErrorClass::Overloaded => (
            503,
            "server_error",
            "overloaded",
            "the model server is overloaded; try again later".to_string(),
        ),
        ErrorClass::Auth => (
            502,
            "server_error",
            "upstream_auth",
            "the model server refused the gateway's credentials".to_string(),
        ),
        ErrorClass::Timeout => (
            504,
            "server_error",
            "upstream_timeout",
            "the model server did not answer in time".to_string(),
        ),
        ErrorClass::Network | ErrorClass::Server => (
            502,
            "server_error",
            "upstream_error",
            "the model server could not be reached or failed".to_string(),
        ),
        ErrorClass::ContextOverflow => (
            400,
            "invalid_request_error",
            "context_length_exceeded",
            "the prompt is over the model's context window".to_string(),
        ),
        ErrorClass::ContentFilter => (
            400,
            "invalid_request_error",
            "content_filter",
            "the model server's content filter refused the request".to_string(),
        ),
        ErrorClass::BadRequest => {
            let status = error
                .status
                .filter(|status| matches!(status, 400 | 409 | 413 | 422))
                .unwrap_or(400);
            let message = match error.status {
                Some(upstream) => format!("the model server refused the request (HTTP {upstream})"),
                None => "the request could not be sent to the model server".to_string(),
            };
            (status, "invalid_request_error", "invalid_request", message)
        }
    };
    let reply = self::error(status, kind, Some(code), None, &message);
    match error.retry_after {
        Some(wait) if status == 429 || status == 503 => {
            reply.with_header("retry-after", wait.as_secs().max(1).to_string())
        }
        _ => reply,
    }
}

/// One admitted call on the host's thread.
struct Upstream<'a> {
    llm: &'a super::LlmFacade,
    facade: &'a EntityFacade,
    caller: &'a Caller,
    target: &'a Target,
    prepared: &'a Prepared,
    level: Option<ReasoningLevel>,
    timeout: Duration,
    /// A chat on the built-in engine ([`local_chat`]).
    local: Option<&'a local_chat::Ask>,
    /// The model a call on the built-in engine opened (a family's variant), named by its `LlmCall` row.
    opened: crate::local::Opened,
}

/// What a call left for its `LlmCall` row.
#[derive(Default)]
struct Outcome {
    status: Option<u16>,
    first_byte_ms: Option<i64>,
    usage: Usage,
    /// The characters of the output passed on (text, reasoning, tool names and arguments), for the estimate.
    output_chars: usize,
    finish: Option<String>,
    error: Option<ProviderError>,
    response: Option<String>,
    /// The whole reply, sent once the call is logged, so a caller that reads its usage finds it.
    reply: Option<Reply>,
    /// Whole audio (its content type and bytes), sent once the call is logged.
    audio: Option<(String, Vec<u8>)>,
    /// The usage is the gateway's estimate (audio calls).
    estimated: bool,
}

impl Upstream<'_> {
    fn run(&self, respond: &mut dyn Respond) {
        let body = match (self.local, self.prepared.kind) {
            (Some(ask), _) => {
                // the cache's namespace: the caller's client (or key) and the request's own key or end user; within it a
                // kept cache is reused only by a prompt with all of its messages (`Ask::conversation`)
                let client = self
                    .caller
                    .client
                    .as_ref()
                    .map_or("", |client| client.client_id.as_str());
                let conversation = format!("gateway:{client}:{}", ask.conversation());
                local_chat::body(ask, self.target, &self.caller.user_id, &conversation)
            }
            (None, Kind::Speech) => speech_body(self.prepared, self.target),
            // the form's text fields as sent (no api-config: that is a chat model's)
            (None, Kind::Transcriptions) => {
                let mut fields = self.prepared.fields.clone();
                fields.insert("model".to_string(), Json::String(self.target.model.name.clone()));
                Json::Object(fields)
            }
            (None, _) => upstream_body(self.prepared, self.target, self.level),
        };
        let url = match self.prepared.kind {
            Kind::Embeddings => super::embed::embeddings_url(&self.target.endpoint),
            Kind::Transcriptions => super::embed::api_url(&self.target.endpoint, "audio/transcriptions"),
            Kind::Speech => super::embed::api_url(&self.target.endpoint, "audio/speech"),
            Kind::Chat | Kind::Responses => self.target.endpoint.request_url(),
        };
        let mut record = CallRecord::new(CallSource::Gateway, self.target);
        record.user_id = Some(self.caller.user_id.clone());
        record.client_id = self.caller.client.as_ref().map(|client| client.client_id.clone());
        let log_content = self.llm.conf().content_log.enabled;
        if log_content {
            // a transcription's audio is not logged: its type and size are
            let mut logged = body.clone();
            if let (Some(audio), Json::Object(map)) = (&self.prepared.audio, &mut logged) {
                map.insert(
                    "file".to_string(),
                    json!({"type": audio.media_type, "declared": audio.declared, "bytes": audio.bytes.len()}),
                );
            }
            record.request_json = Some(logged.to_string());
        }
        let started = Instant::now();
        let cancel = respond.gone();
        let mut outcome = match (self.local, self.prepared.kind) {
            (Some(ask), _) => self.local_chat(ask, &body, respond, started, &cancel),
            (None, Kind::Transcriptions) => self.transcription(&url, started, &cancel),
            (None, Kind::Speech) => self.speech(&url, &body, respond, started, &cancel),
            (None, _) if self.prepared.stream => self.stream(&url, &body, respond, started, &cancel),
            (None, _) => self.whole(&url, &body, started, &cancel),
        };
        record.duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
        record.opened(&self.opened);
        record.http_status = outcome.status;
        record.first_token_ms = outcome.first_byte_ms;
        record.usage = outcome.usage;
        record.usage_estimated = outcome.estimated && !record.usage.is_zero();
        // the model read the prompt and wrote what was passed on even when no usage came (a cut stream): estimate it,
        // so the quotas count it
        if record.usage.is_zero() && outcome.status.is_some_and(|status| (200..300).contains(&status)) {
            let estimator = super::tokens::Estimator::for_model(&self.target.model);
            record.usage = Usage {
                input: self.prepared.prompt_tokens(self.target),
                output: estimator.tokens_of_chars(outcome.output_chars),
                ..Usage::default()
            };
            record.usage_estimated = !record.usage.is_zero();
        }
        record.finish = outcome
            .finish
            .take()
            .or_else(|| outcome.error.as_ref().map(|_| "error".to_string()));
        if let Some(error) = &outcome.error {
            record.error_class = Some(error.class.as_str().to_string());
            record.error_text = Some(error.to_string());
        }
        if log_content {
            record.response_json = outcome.response.take();
        }
        if let Err(error) = self.llm.record_call(self.facade, self.target, &record) {
            tracing::error!(
                "the gateway call to model {} was not logged: {error}",
                self.target.model.id
            );
        }
        if let Some(reply) = outcome.reply.take() {
            respond.reply(reply);
        } else if let Some((content_type, bytes)) = outcome.audio.take() {
            let idle = Duration::from_secs(self.target.endpoint.idle_timeout.max(1));
            if respond.start_bytes(&content_type) {
                for piece in bytes.chunks(64 * 1024) {
                    if !respond.send_bytes(piece, Instant::now() + idle) {
                        break;
                    }
                }
            }
        }
    }

    /// The usage and finish of a whole response, as the protocol's decoder reads it.
    fn read_body(&self, json: &Json, outcome: &mut Outcome) {
        if self.prepared.kind == Kind::Embeddings {
            outcome.usage = super::embed::usage_of(json);
            outcome.finish = Some("stop".to_string());
            return;
        }
        let mut decoder = provider::protocol(self.target.endpoint.protocol).decoder();
        let mut events = Vec::new();
        decoder.body(json, &mut events);
        if !events.iter().any(|event| matches!(event, ProviderEvent::Finish(_))) {
            decoder.end(&mut events);
        }
        note_events(&events, outcome);
    }

    fn fail(&self, outcome: &mut Outcome, error: ProviderError) {
        outcome.reply = Some(upstream_error(&error, &self.target.model.id));
        outcome.error = Some(error);
    }

    /// A whole call, dropped when the caller goes away (`cancel`).
    fn whole(&self, url: &str, body: &Json, started: Instant, cancel: &CancelToken) -> Outcome {
        let mut outcome = Outcome::default();
        if crate::local::is_local(self.target) {
            match local_embeddings(
                self.target,
                body,
                &crate::local::Call::new(Some(started + self.timeout), Some(cancel)).noting(&self.opened),
            ) {
                Ok(json) => {
                    outcome.status = Some(200);
                    outcome.first_byte_ms = Some(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX));
                    outcome.response = Some(json.to_string());
                    self.read_body(&json, &mut outcome);
                    outcome.reply = Some(Reply::json(200, &json));
                }
                // the caller's own request (its input, dimensions or encoding) is told why; the engine's refusals carry
                // a code and answer as a model server's
                Err(error) if error.class == ErrorClass::BadRequest && error.code.is_none() => {
                    outcome.reply = Some(invalid(None, "invalid_value", &error.message));
                    outcome.error = Some(error);
                }
                Err(error) => self.fail(&mut outcome, error),
            }
            return outcome;
        }
        let limits = pump::Limits::new(self.timeout, Some(started + self.timeout));
        match super::embed::post(self.target, url, body, &limits, cancel, provider::MAX_JSON_BODY) {
            Ok(Some(posted)) => {
                outcome.status = Some(posted.status);
                outcome.first_byte_ms = posted.first_byte_ms;
                outcome.response = Some(posted.body.clone());
                if (200..300).contains(&posted.status) {
                    match serde_json::from_str::<Json>(&posted.body) {
                        Ok(json) => {
                            self.read_body(&json, &mut outcome);
                            outcome.reply = Some(Reply::json(200, &json));
                        }
                        Err(problem) => self.fail(
                            &mut outcome,
                            ProviderError::new(ErrorClass::Server, format!("the response is not JSON: {problem}")),
                        ),
                    }
                } else {
                    let mut error = provider::classify::classify_http(posted.status, &posted.headers, &posted.body);
                    error.status = Some(posted.status);
                    self.fail(&mut outcome, error);
                }
            }
            Ok(None) => outcome.finish = Some("canceled".to_string()),
            Err(error) => self.fail(&mut outcome, error),
        }
        outcome
    }

    fn stream(
        &self,
        url: &str,
        body: &Json,
        respond: &mut dyn Respond,
        started: Instant,
        cancel: &CancelToken,
    ) -> Outcome {
        let mut outcome = Outcome::default();
        let idle = Duration::from_secs(self.target.endpoint.idle_timeout.max(1));
        let call_deadline = started + self.timeout;
        let limits = pump::Limits::new(idle, Some(call_deadline));
        let (status, headers, stream) =
            match provider::open_json(self.target, url, body, "text/event-stream", &limits, cancel) {
                Ok(Some(opened)) => opened,
                Ok(None) => {
                    outcome.finish = Some("canceled".to_string());
                    return outcome;
                }
                Err(error) => {
                    self.fail(&mut outcome, error);
                    return outcome;
                }
            };
        outcome.status = Some(status);
        if !(200..300).contains(&status) {
            let (text, _) = provider::read_capped(stream, &limits, cancel, provider::MAX_ERROR_BODY);
            let mut error = provider::classify::classify_http(status, &headers, &text);
            error.status = Some(status);
            outcome.response = Some(text);
            self.fail(&mut outcome, error);
            return outcome;
        }
        let json_body = headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("content-type") && value.to_ascii_lowercase().contains("application/json")
        });
        if json_body {
            // a server that does not stream answers whole; the caller gets that
            let (text, _) = provider::read_capped(stream, &limits, cancel, provider::MAX_JSON_BODY);
            outcome.response = Some(text.clone());
            match serde_json::from_str::<Json>(&text) {
                Ok(json) => {
                    self.read_body(&json, &mut outcome);
                    outcome.reply = Some(Reply::json(200, &json));
                }
                Err(problem) => self.fail(
                    &mut outcome,
                    ProviderError::new(ErrorClass::Server, format!("the response is not JSON: {problem}")),
                ),
            }
            return outcome;
        }
        if !respond.start() {
            outcome.finish = Some("canceled".to_string());
            return outcome;
        }
        // each write must be taken within the idle limit and the call's deadline: a caller that stops reading is gone
        let send_by = || (Instant::now() + idle).min(call_deadline);
        let mut parser = sse::SseParser::new();
        let mut decoder = provider::protocol(self.target.endpoint.protocol).decoder();
        let mut events: Vec<ProviderEvent> = Vec::new();
        let mut logged = String::new();
        let mut first_byte_ms = None;
        let (mut gone, mut done, mut failure) = (false, false, None::<String>);
        let mut forward = |frame: &sse::Frame, events: &mut Vec<ProviderEvent>, respond: &mut dyn Respond| -> Step {
            if first_byte_ms.is_none() {
                first_byte_ms = Some(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX));
            }
            if logged.len() < MAX_LOGGED_STREAM {
                logged.push_str(&frame.data);
                logged.push('\n');
            }
            if frame.is_done() {
                return if respond.send("data: [DONE]\n\n", send_by()) {
                    Step::Done
                } else {
                    Step::Gone
                };
            }
            decoder.frame(frame, events);
            if self.prepared.kind == Kind::Chat && !self.prepared.include_usage && is_usage_chunk(&frame.data) {
                return Step::Sent;
            }
            let data = frame.data.replace('\n', "\ndata: ");
            let text = match &frame.event {
                Some(event) => format!("event: {event}\ndata: {data}\n\n"),
                None => format!("data: {data}\n\n"),
            };
            if respond.send(&text, send_by()) {
                Step::Sent
            } else {
                Step::Gone
            }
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
                match forward(&frame, &mut events, respond) {
                    Step::Sent => {}
                    Step::Done => {
                        done = true;
                        return false;
                    }
                    Step::Gone => {
                        gone = true;
                        return false;
                    }
                }
            }
            true
        });
        if end == pump::End::Done && !done && !gone {
            if let Some(frame) = parser.finish() {
                match forward(&frame, &mut events, respond) {
                    Step::Done => done = true,
                    Step::Gone => gone = true,
                    Step::Sent => {}
                }
            }
        }
        // the decoder's own end: what it says when the stream ended without its finish
        let finished = done || events.iter().any(|event| matches!(event, ProviderEvent::Finish(_)));
        if !events.iter().any(|event| matches!(event, ProviderEvent::Finish(_))) {
            decoder.end(&mut events);
        }
        note_events(&events, &mut outcome);
        outcome.first_byte_ms = first_byte_ms;
        outcome.response = Some(logged);
        let ended_badly = match (&end, failure) {
            (_, Some(problem)) => Some(ProviderError::new(ErrorClass::Server, problem)),
            (pump::End::Failed(message), None) => Some(ProviderError::new(ErrorClass::Network, message.clone())),
            (pump::End::Idle, None) => Some(ProviderError::new(
                ErrorClass::Timeout,
                format!("no bytes from the model for {} s", idle.as_secs()),
            )),
            (pump::End::Deadline, None) => Some(ProviderError::new(
                ErrorClass::Timeout,
                "the call passed the gateway's timeout",
            )),
            _ if !finished => Some(ProviderError::new(
                ErrorClass::Server,
                "the stream ended before its end",
            )),
            _ => None,
        };
        if gone || cancel.is_canceled() {
            outcome.finish = Some("canceled".to_string());
            outcome.error = None;
        } else if let Some(error) = ended_badly {
            // not [DONE], as if it had ended well: an error frame the caller's client raises
            let frame = upstream_error(&error, &self.target.model.id).body;
            let _ = respond.send(&format!("data: {frame}\n\n"), send_by());
            outcome.finish = None;
            outcome.error = Some(error);
        }
        outcome
    }
}

/// The text of a transcription as the caller asked for it: the JSON, or its `text` as `text/plain`.
fn transcription_reply(json: &Json, format: TextFormat) -> Reply {
    match format {
        TextFormat::Text => Reply {
            status: 200,
            headers: vec![
                ("content-type".to_string(), "text/plain; charset=utf-8".to_string()),
                ("cache-control".to_string(), "no-store".to_string()),
            ],
            body: format!("{}\n", json.get("text").and_then(Json::as_str).unwrap_or_default()),
        },
        TextFormat::Json | TextFormat::Verbose => Reply::json(200, json),
    }
}

/// The OpenAI shape of a built-in engine's transcript: `{text, usage}`, or with `verbose_json` the language, duration,
/// segments and (asked for) words.
fn transcript_json(
    transcript: &crate::local::Transcript,
    seconds: f32,
    format: TextFormat,
    words: bool,
    asked_language: Option<&str>,
) -> Json {
    let text = transcript.text();
    let usage = json!({"type": "duration", "seconds": seconds.ceil() as u64});
    if format != TextFormat::Verbose {
        return json!({"text": text, "usage": usage});
    }
    let segments: Vec<Json> = transcript
        .segments
        .iter()
        .enumerate()
        .map(|(id, segment)| {
            json!({"id": id, "seek": 0, "start": segment.start, "end": segment.end, "text": segment.text,
                "tokens": [], "temperature": 0.0, "avg_logprob": 0.0, "compression_ratio": 0.0, "no_speech_prob": 0.0})
        })
        .collect();
    let mut out = json!({
        "task": "transcribe",
        "language": transcript.language.as_deref().or(asked_language).unwrap_or_default(),
        "duration": seconds,
        "text": text,
        "segments": segments,
        "usage": usage,
    });
    if words {
        out["words"] = transcript
            .segments
            .iter()
            .flat_map(|segment| &segment.words)
            .map(|word| json!({"word": word.text, "start": word.start, "end": word.end}))
            .collect();
    }
    out
}

/// The use an OpenAI-shaped server reports for a transcription (`usage` of type `tokens`), if it does.
fn transcription_usage(json: &Json) -> Option<Usage> {
    let usage = json.get("usage")?;
    let input = usage.get("input_tokens").and_then(Json::as_u64)?;
    Some(Usage {
        input,
        output: usage.get("output_tokens").and_then(Json::as_u64).unwrap_or(0),
        ..Usage::default()
    })
}

/// The keys of a model's `api-config` a speech call takes as its defaults; any other (a chat model's `max_tokens`,
/// `reasoning`) is not sent.
const SPEECH_CONFIG: [&str; 4] = ["voice", "speed", "instructions", "sample_rate"];

/// The body of a speech call to an endpoint: the speech keys of the model's `api-config` ([`SPEECH_CONFIG`]: a voice
/// it speaks in by default), the request's fields over them, the format (`wav` when the request names none) and the
/// provider's model name.
fn speech_body(prepared: &Prepared, target: &Target) -> Json {
    let mut body: Map<String, Json> = match &target.model.api_config {
        Some(Json::Object(config)) => config
            .iter()
            .filter(|(key, _)| SPEECH_CONFIG.contains(&key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
        _ => Map::new(),
    };
    for (key, value) in &prepared.fields {
        if !value.is_null() {
            body.insert(key.clone(), value.clone());
        }
    }
    let format = SpeechFormat::parse(prepared.fields.get("response_format")).unwrap_or(SpeechFormat::Wav);
    body.insert("response_format".to_string(), Json::String(format.as_str().to_string()));
    body.insert("model".to_string(), Json::String(target.model.name.clone()));
    Json::Object(body)
}

/// A multipart form of `fields` and one file, with a boundary that is in neither (so no text of the caller's can end a
/// part or start one).
fn multipart_form(fields: &[(&str, String)], file: &[u8], file_name: &str, media_type: &str) -> (String, Vec<u8>) {
    let mut serial = run_serial();
    let boundary = loop {
        let boundary = format!("moqui-gateway-{serial:016x}");
        let inside = |bytes: &[u8]| {
            bytes
                .windows(boundary.len())
                .any(|window| window == boundary.as_bytes())
        };
        if !inside(file) && !fields.iter().any(|(_, value)| inside(value.as_bytes())) {
            break boundary;
        }
        serial = serial.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    };
    let mut body = Vec::with_capacity(file.len() + 1024);
    for (name, value) in fields {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\nContent-Type: {media_type}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(file);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

/// A number that differs from call to call, for a boundary.
fn run_serial() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos() as u64);
    now ^ NEXT
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

/// What the speech route asks of a model on the built-in engine.
pub(crate) struct SpeakAsk<'a> {
    pub text: &'a str,
    /// A voice of the model; `None` is its default (its `api-config` may name one).
    pub voice: Option<&'a str>,
    /// 1.0 is the model's own.
    pub speed: Option<f32>,
}

/// `ask` spoken by a model on the built-in engine through the speak routing ([`crate::speak::speak_with`], which
/// `speak#Text` shares: its checks, the engine's places, frames of at most 80 ms): `on_frame` gets each piece of 24 kHz
/// mono audio as the model makes it and returns false to stop, which ends the call with `Ok`.
///
/// # Errors
///
/// The routing's [`moqui_core::llm_hooks::SpeechError`] as a provider error with its code: `invalid` (the caller's
/// request) a refusal, `timeout` a timeout, `notBuiltIn`, `notConfigured` and `failed` the server's.
pub(crate) fn speak_on_engine(
    target: &Target,
    ask: &SpeakAsk<'_>,
    call: &crate::local::Call<'_>,
    on_frame: &mut dyn FnMut(&[f32]) -> bool,
) -> Result<(), ProviderError> {
    let speech = crate::speak::Speech {
        text: ask.text,
        voice: ask.voice,
        language: None,
        speed: ask.speed,
    };
    crate::speak::speak_with(target, &speech, on_frame, call)
        .map(drop)
        .map_err(|error| {
            let class = match error.code {
                "invalid" => ErrorClass::BadRequest,
                "timeout" => ErrorClass::Timeout,
                _ => ErrorClass::Server,
            };
            let mut out = ProviderError::new(class, error.message);
            out.code = Some(error.code.to_string());
            out
        })
}

/// 24 kHz mono samples in -1..1 as 16-bit little-endian bytes.
fn pcm_bytes(pcm: &[f32]) -> Vec<u8> {
    pcm.iter()
        .flat_map(|sample| moqui_audio::to_i16(*sample).to_le_bytes())
        .collect()
}

impl Upstream<'_> {
    /// A transcription: on the built-in engine in this process, else a form to the endpoint's
    /// `/v1/audio/transcriptions`.
    fn transcription(&self, url: &str, started: Instant, cancel: &CancelToken) -> Outcome {
        let mut outcome = Outcome {
            estimated: true,
            ..Outcome::default()
        };
        let Some(audio) = &self.prepared.audio else {
            outcome.reply = Some(invalid(Some("file"), "invalid_value", "there is no audio"));
            return outcome;
        };
        let format = TextFormat::of(&self.prepared.fields);
        let words = self
            .prepared
            .fields
            .get("timestamp_granularities")
            .and_then(Json::as_array)
            .is_some_and(|items| items.iter().any(|item| item.as_str() == Some("word")));
        let language = self.prepared.fields.get("language").and_then(Json::as_str);
        let estimator = super::tokens::Estimator::for_model(&self.target.model);
        let local = crate::local::is_local(self.target);
        let answered = if local {
            let call = crate::local::Call::new(Some(started + self.timeout), Some(cancel)).noting(&self.opened);
            self.transcribe_on_engine(audio, format, words, language, &call)
        } else {
            self.transcribe_upstream(url, audio, format, words, started, cancel, &mut outcome)
        };
        match answered {
            Ok(Some(json)) => {
                outcome.status = Some(200);
                outcome
                    .first_byte_ms
                    .get_or_insert(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX));
                let text = json.get("text").and_then(Json::as_str).unwrap_or_default();
                outcome.usage = match transcription_usage(&json) {
                    Some(usage) => {
                        outcome.estimated = false;
                        usage
                    }
                    None => Usage {
                        input: audio.tokens() + self.prepared.prompt_tokens(self.target),
                        output: estimator.tokens_of_chars(text.chars().count()),
                        ..Usage::default()
                    },
                };
                outcome.finish = Some("stop".to_string());
                outcome.response = Some(json.to_string());
                outcome.reply = Some(transcription_reply(&json, format));
            }
            Ok(None) => outcome.finish = Some("canceled".to_string()),
            // the caller's audio (it does not decode, or is too long) is told why
            Err(error) if local && error.code.as_deref() == Some("invalid") => {
                outcome.reply = Some(invalid(Some("file"), "invalid_value", &error.message));
                outcome.error = Some(error);
            }
            Err(error) if local && error.code.as_deref() == Some("canceled") => {
                outcome.finish = Some("canceled".to_string());
            }
            Err(error) => self.fail(&mut outcome, error),
        }
        outcome
    }

    /// The transcript of a model on the built-in engine, as the OpenAI JSON.
    fn transcribe_on_engine(
        &self,
        audio: &Audio,
        format: TextFormat,
        words: bool,
        language: Option<&str>,
        call: &crate::local::Call<'_>,
    ) -> Result<Option<Json>, ProviderError> {
        let heard = crate::local::engine_for(&self.target.model).and_then(|engine| {
            crate::local::with_permit(call, || {
                let pcm = crate::local::pcm16k(&audio.bytes, crate::local::DEFAULT_AUDIO_SECONDS)?;
                let seconds = pcm.len() as f32 / crate::local::STT_RATE as f32;
                let options = crate::local::TranscribeOptions {
                    language: language.map(str::to_string),
                    timestamps: words,
                };
                Ok((engine.transcribe(&self.target.model, &pcm, &options, call)?, seconds))
            })
        });
        match heard {
            Ok((transcript, seconds)) => Ok(Some(transcript_json(&transcript, seconds, format, words, language))),
            Err(error) => Err(error.to_provider()),
        }
    }

    /// The JSON an endpoint answers a transcription form with (`verbose_json` when the caller asked for it, else
    /// `json`); `None` when the caller went away first.
    #[allow(clippy::too_many_arguments)]
    fn transcribe_upstream(
        &self,
        url: &str,
        audio: &Audio,
        format: TextFormat,
        words: bool,
        started: Instant,
        cancel: &CancelToken,
        outcome: &mut Outcome,
    ) -> Result<Option<Json>, ProviderError> {
        let media_type = audio.media_type.as_deref().unwrap_or("application/octet-stream");
        let mut fields: Vec<(&str, String)> = vec![
            ("model", self.target.model.name.clone()),
            (
                "response_format",
                if format == TextFormat::Verbose {
                    "verbose_json"
                } else {
                    "json"
                }
                .to_string(),
            ),
        ];
        for key in ["language", "prompt"] {
            if let Some(value) = self.prepared.fields.get(key).and_then(Json::as_str) {
                fields.push((key, value.to_string()));
            }
        }
        if let Some(temperature) = self.prepared.fields.get("temperature") {
            fields.push(("temperature", temperature.to_string()));
        }
        if format == TextFormat::Verbose {
            fields.push(("timestamp_granularities[]", "segment".to_string()));
            if words {
                fields.push(("timestamp_granularities[]", "word".to_string()));
            }
        }
        let file_name = format!("audio.{}", audio_extension(media_type));
        let (content_type, body) = multipart_form(&fields, &audio.bytes, &file_name, media_type);
        let limits = pump::Limits::new(self.timeout, Some(started + self.timeout));
        let Some((status, headers, stream)) = provider::open_body(
            self.target,
            url,
            bytes::Bytes::from(body),
            &content_type,
            "application/json",
            &limits,
            cancel,
        )?
        else {
            return Ok(None);
        };
        outcome.status = Some(status);
        outcome.first_byte_ms = Some(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX));
        let (text, end) = provider::read_capped(stream, &limits, cancel, provider::MAX_JSON_BODY);
        match end {
            pump::End::Done | pump::End::Stopped => {}
            pump::End::Canceled => return Ok(None),
            pump::End::Failed(message) => return Err(ProviderError::new(ErrorClass::Network, message)),
            end => {
                return Err(ProviderError::new(
                    ErrorClass::Timeout,
                    format!("the response of the model server did not end in time ({end:?})"),
                ))
            }
        }
        if !(200..300).contains(&status) {
            outcome.response = Some(text.clone());
            let mut error = provider::classify::classify_http(status, &headers, &text);
            error.status = Some(status);
            return Err(error);
        }
        let json: Json = serde_json::from_str(&text).map_err(|problem| {
            ProviderError::new(ErrorClass::Server, format!("the response is not JSON: {problem}"))
        })?;
        if !json.get("text").is_some_and(Json::is_string) {
            return Err(ProviderError::new(ErrorClass::Server, "the response has no text"));
        }
        Ok(Some(json))
    }

    /// A speech call: on the built-in engine in this process, else the endpoint's `/v1/audio/speech`.
    fn speech(
        &self,
        url: &str,
        body: &Json,
        respond: &mut dyn Respond,
        started: Instant,
        cancel: &CancelToken,
    ) -> Outcome {
        let mut outcome = Outcome {
            estimated: true,
            ..Outcome::default()
        };
        let format = SpeechFormat::parse(self.prepared.fields.get("response_format")).unwrap_or(SpeechFormat::Wav);
        // the audio's use by its length, whatever its format: a token a kilobyte of its 24 kHz 16-bit samples when they
        // are made here, else estimated from the text
        let (output, made) = if crate::local::is_local(self.target) {
            let samples = self.speak_here(format, respond, started, cancel, &mut outcome);
            (
                samples * 2 / AUDIO_BYTES_PER_TOKEN,
                json!({"format": format.as_str(), "samples": samples}),
            )
        } else {
            let bytes = self.speak_upstream(url, body, format, respond, started, cancel, &mut outcome);
            (
                speech_tokens(self.prepared.prompt_chars, &self.prepared.fields),
                json!({"format": format.as_str(), "bytes": bytes}),
            )
        };
        if outcome.status.is_some_and(|status| (200..300).contains(&status)) {
            outcome.usage = Usage {
                input: self.prepared.prompt_tokens(self.target),
                output: output.max(1),
                ..Usage::default()
            };
            outcome.response = Some(made.to_string());
        }
        outcome
    }

    /// Speech of a model on the built-in engine: PCM written to the caller as the model speaks it, WAV and Ogg Opus made
    /// whole and sent once the call is logged. A failure after the PCM started aborts its body. The samples made.
    fn speak_here(
        &self,
        format: SpeechFormat,
        respond: &mut dyn Respond,
        started: Instant,
        cancel: &CancelToken,
        outcome: &mut Outcome,
    ) -> u64 {
        let call = crate::local::Call::new(Some(started + self.timeout), Some(cancel)).noting(&self.opened);
        let fields = &self.prepared.fields;
        let ask = SpeakAsk {
            text: fields.get("input").and_then(Json::as_str).unwrap_or_default(),
            voice: fields.get("voice").and_then(Json::as_str),
            speed: fields.get("speed").and_then(Json::as_f64).map(|speed| speed as f32),
        };
        let idle = Duration::from_secs(self.target.endpoint.idle_timeout.max(1));
        let call_deadline = started + self.timeout;
        let mut samples: Vec<i16> = Vec::new();
        let (mut made, mut body_started, mut gone) = (0_u64, false, false);
        let mut first_byte_ms = None;
        let spoken = speak_on_engine(self.target, &ask, &call, &mut |pcm| {
            first_byte_ms.get_or_insert(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX));
            made += pcm.len() as u64;
            if format != SpeechFormat::Pcm {
                samples.extend(pcm.iter().map(|sample| moqui_audio::to_i16(*sample)));
                return true;
            }
            if !body_started {
                if !respond.start_bytes(format.content_type()) {
                    gone = true;
                    return false;
                }
                body_started = true;
            }
            if !respond.send_bytes(&pcm_bytes(pcm), (Instant::now() + idle).min(call_deadline)) {
                gone = true;
                return false;
            }
            true
        });
        outcome.first_byte_ms = first_byte_ms;
        if body_started {
            // what was sent is counted, however the call ends
            outcome.status = Some(200);
        }
        if gone || cancel.is_canceled() {
            outcome.finish = Some("canceled".to_string());
            return made;
        }
        if let Err(error) = spoken {
            if body_started {
                // the audio so far went out; the body is aborted, so it is not taken as whole, and the call logged failed
                tracing::warn!(
                    "the gateway's speech of model {} failed after it started: {}",
                    self.target.model.id,
                    error.message
                );
                respond.fail_bytes();
                outcome.error = Some(error);
            } else if error.code.as_deref() == Some("invalid") {
                outcome.reply = Some(invalid(None, "invalid_value", &error.message));
                outcome.error = Some(error);
            } else {
                self.fail(outcome, error);
            }
            return made;
        }
        outcome.status = Some(200);
        outcome.finish = Some("stop".to_string());
        match format {
            SpeechFormat::Pcm if !body_started => {
                // no frame at all: an empty body
                let _ = respond.start_bytes(format.content_type());
            }
            SpeechFormat::Pcm => {}
            SpeechFormat::Opus => {
                let pcm48 = moqui_audio::resample::resample(&samples, crate::local::TTS_RATE, 48_000);
                match moqui_audio::ogg::encode_opus(&pcm48, (run_serial() & 0xffff_ffff) as u32) {
                    Ok(bytes) => outcome.audio = Some((format.content_type().to_string(), bytes)),
                    Err(problem) => {
                        self.fail(
                            outcome,
                            ProviderError::new(ErrorClass::Server, format!("the speech was not encoded: {problem}")),
                        );
                        outcome.status = None;
                    }
                }
            }
            _ => {
                let bytes = moqui_audio::wav::write(&samples, crate::local::TTS_RATE);
                outcome.audio = Some((format.content_type().to_string(), bytes));
            }
        }
        made
    }

    /// Speech of a model on an endpoint: its audio written to the caller as it comes, with its content type; a body that
    /// fails part way (or ends short of its `Content-Length`) is aborted. The bytes passed on.
    #[allow(clippy::too_many_arguments)]
    fn speak_upstream(
        &self,
        url: &str,
        body: &Json,
        format: SpeechFormat,
        respond: &mut dyn Respond,
        started: Instant,
        cancel: &CancelToken,
        outcome: &mut Outcome,
    ) -> u64 {
        let idle = Duration::from_secs(self.target.endpoint.idle_timeout.max(1));
        let call_deadline = started + self.timeout;
        let limits = pump::Limits::new(idle, Some(call_deadline));
        let (status, headers, stream) = match provider::open_json(self.target, url, body, "audio/*", &limits, cancel) {
            Ok(Some(opened)) => opened,
            Ok(None) => {
                outcome.finish = Some("canceled".to_string());
                return 0;
            }
            Err(error) => {
                self.fail(outcome, error);
                return 0;
            }
        };
        outcome.first_byte_ms = Some(i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX));
        if !(200..300).contains(&status) {
            let (text, _) = provider::read_capped(stream, &limits, cancel, provider::MAX_ERROR_BODY);
            let mut error = provider::classify::classify_http(status, &headers, &text);
            error.status = Some(status);
            outcome.status = Some(status);
            outcome.response = Some(text);
            self.fail(outcome, error);
            return 0;
        }
        let upstream_type = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            .map(|(_, value)| value.trim().to_ascii_lowercase());
        let content_type = match upstream_type {
            Some(kind) if kind.starts_with("audio/") && kind.len() <= 80 && !kind.contains(['\r', '\n']) => kind,
            Some(kind) if kind.contains("json") || kind.starts_with("text/") => {
                let (text, _) = provider::read_capped(stream, &limits, cancel, provider::MAX_ERROR_BODY);
                outcome.response = Some(text);
                self.fail(
                    outcome,
                    ProviderError::new(
                        ErrorClass::Server,
                        format!("the model server answered {kind}, not audio"),
                    ),
                );
                return 0;
            }
            _ => format.content_type().to_string(),
        };
        outcome.status = Some(status);
        if !respond.start_bytes(&content_type) {
            outcome.finish = Some("canceled".to_string());
            return 0;
        }
        let (mut sent, mut gone) = (0_u64, false);
        let end = stream.pump(&limits, cancel, |bytes| {
            if respond.send_bytes(bytes, (Instant::now() + idle).min(call_deadline)) {
                sent += bytes.len() as u64;
                true
            } else {
                gone = true;
                false
            }
        });
        if gone || cancel.is_canceled() || end == pump::End::Canceled {
            outcome.finish = Some("canceled".to_string());
            return sent;
        }
        let declared = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.trim().parse::<u64>().ok());
        let failed = match end {
            pump::End::Failed(message) => Some(ProviderError::new(ErrorClass::Network, message)),
            pump::End::Done if declared.is_some_and(|length| sent < length) => Some(ProviderError::new(
                ErrorClass::Network,
                format!(
                    "the model server's audio ended at {sent} of {} bytes",
                    declared.unwrap_or_default()
                ),
            )),
            pump::End::Idle => Some(ProviderError::new(
                ErrorClass::Timeout,
                format!("no bytes from the model for {} s", idle.as_secs()),
            )),
            pump::End::Deadline => Some(ProviderError::new(
                ErrorClass::Timeout,
                "the call passed the gateway's timeout",
            )),
            _ => None,
        };
        match failed {
            // the audio so far went out; the body is aborted, so it is not taken as whole, and the call logged failed
            Some(error) => {
                respond.fail_bytes();
                outcome.error = Some(error);
            }
            None => outcome.finish = Some("stop".to_string()),
        }
        sent
    }
}

/// What forwarding one frame did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Sent,
    /// The `[DONE]` frame: the stream is over.
    Done,
    /// The caller went away or stopped reading.
    Gone,
}

/// A Chat Completions chunk that holds only the usage (`choices` empty), which the caller did not ask for.
fn is_usage_chunk(data: &str) -> bool {
    serde_json::from_str::<Json>(data).is_ok_and(|chunk| {
        chunk.get("choices").and_then(Json::as_array).is_some_and(Vec::is_empty)
            && chunk.get("usage").is_some_and(|usage| !usage.is_null())
    })
}

/// The last usage, the finish and the output's characters of decoded events.
fn note_events(events: &[ProviderEvent], outcome: &mut Outcome) {
    for event in events {
        match event {
            ProviderEvent::Usage(usage) => outcome.usage = *usage,
            ProviderEvent::Text { delta, .. }
            | ProviderEvent::Reasoning { delta }
            | ProviderEvent::ToolArgs { delta, .. } => {
                outcome.output_chars += delta.chars().count();
            }
            ProviderEvent::ToolStart { name, .. } => outcome.output_chars += name.chars().count(),
            ProviderEvent::Finish(finish) => {
                outcome.finish = Some(finish.as_str().to_string());
                if let Some(error) = finish.error() {
                    outcome.error = Some(error.clone());
                }
            }
            _ => {}
        }
    }
}

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, store_api_client)?;
    rust_service!(map, make_api_client_key)?;
    Ok(())
}

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, Error>;

fn add_error(text: impl Into<String>) {
    let text = text.into();
    ExecutionContext::with_current(|ctx| ctx.message().add_error(text));
}

fn param(parameters: &Parameters, key: &str) -> Option<String> {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(|value| to_plain_string(value).trim().to_string())
        .filter(|text| !text.is_empty())
}

/// The scopes a client may have.
const SCOPES: [&str; 3] = ["a2a", "mcp", "gateway"];

/// `store#LlmApiClient` (AgentAdmin): create or change a client. Its credential is an app password of its user
/// (`appPasswordId`) or a login key of its user (`loginKey`, the key itself, kept only as its hash and never shown);
/// a new client needs one. Refused: a user that does not exist, a credential that is not the user's, a scope that is
/// not a2a, mcp or gateway, and a second client with the gateway scope for the same credential (the gateway would not
/// know whose limits apply). A field left out keeps its value. Out: `clientId`.
/// What a client key made here is named in its user's device list, so the next one made ends it.
fn client_key_device(client_id: &str) -> String {
    format!("LLM gateway client {client_id}")
}

/// `make#LlmApiClientKey` (AgentAdmin, after a recent sign-in): a new key of the client's user that opens the LLM
/// gateway alone (`UserLoginKey.scope` gateway; [`moqui_core::user::get_scoped_key_for`], so a key of another account
/// than yours needs ADMIN_LOGIN_AS and an account holding nothing you lack), kept on the client as its hash and given
/// once in `loginKey`. The key this service made for the client before ends now. A client without the gateway scope
/// is refused: the key opens nothing else.
fn make_api_client_key(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !moqui_core::user::has_permission("AgentAdmin").unwrap_or(false) {
        add_error("this needs the AgentAdmin permission");
        return Ok(BTreeMap::new());
    }
    // a lasting credential: the session's user signed in or confirmed who they are in the last five minutes (SEC-ADM-03)
    let internal = ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false);
    if !internal && !moqui_core::user::recent_auth(5 * 60 * 1000) {
        add_error("Confirm who you are (sign in again) to make a key");
        return Ok(BTreeMap::new());
    }
    let Some(client_id) = param(parameters, "clientId") else {
        add_error("clientId is required");
        return Ok(BTreeMap::new());
    };
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let Some(mut row) = facade
        .find(LLM_API_CLIENT)?
        .eq("clientId", Value::string(&client_id))
        .for_update(true)
        .one()?
    else {
        add_error(format!("there is no client {client_id}"));
        return Ok(BTreeMap::new());
    };
    if !has_gateway_scope(&row) {
        add_error(format!(
            "client {client_id} has no gateway scope, and a key made here opens the gateway alone"
        ));
        return Ok(BTreeMap::new());
    }
    let Some(user_id) = text_of(&row, "userId") else {
        add_error(format!("client {client_id} has no user"));
        return Ok(BTreeMap::new());
    };
    let device = client_key_device(&client_id);
    let key = match moqui_core::user::get_scoped_key_for(&user_id, "gateway", &device) {
        Ok(key) => key,
        Err(error) => {
            crate::add_caught(error.message().to_string(), &error);
            return Ok(BTreeMap::new());
        }
    };
    // the key made here before, and only that one (a key the admin gave from elsewhere is the user's to end)
    if let Some(previous) = text_of(&row, "loginKey") {
        let rows = facade
            .find("moqui.security.UserLoginKey")?
            .eq("loginKey", Value::string(&previous))
            .eq("userId", Value::string(&user_id))
            .eq("scope", Value::string("gateway"))
            .eq("deviceName", Value::string(&device))
            .list()?;
        for mut old in rows.values().iter().cloned() {
            old.set("thruDate", moqui_core::user::now_value());
            old.update(facade)?;
        }
    }
    row.set("loginKey", Value::string(moqui_core::user::hash_login_key(&key)?));
    row.update(facade)?;
    Ok(BTreeMap::from([("loginKey".to_string(), Value::string(key))]))
}

fn store_api_client(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !moqui_core::user::has_permission("AgentAdmin").unwrap_or(false) {
        add_error("this needs the AgentAdmin permission");
        return Ok(BTreeMap::new());
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let client_id = param(parameters, "clientId");
    let existing = match &client_id {
        Some(id) => facade
            .find(LLM_API_CLIENT)?
            .eq("clientId", Value::string(id))
            .for_update(true)
            .one()?,
        None => None,
    };
    let value_of = |field: &str| -> Option<String> {
        if parameters.contains_key(field) {
            param(parameters, field)
        } else {
            existing.as_ref().and_then(|row| text_of(row, field))
        }
    };
    let Some(user_id) = value_of("userId") else {
        add_error("userId is required: the user the client calls as");
        return Ok(BTreeMap::new());
    };
    if facade
        .find("moqui.security.UserAccount")?
        .eq("userId", Value::string(&user_id))
        .one()?
        .is_none()
    {
        add_error(format!("there is no user {user_id}"));
        return Ok(BTreeMap::new());
    }
    let login_key = match param(parameters, "loginKey") {
        Some(key) => {
            let hash = moqui_core::user::hash_login_key(&key)?;
            let owner = facade
                .find("moqui.security.UserLoginKey")?
                .eq("loginKey", Value::string(&hash))
                .one()?
                .and_then(|row| text_of(&row, "userId"));
            if owner.as_deref() != Some(user_id.as_str()) {
                add_error(format!("the login key given is not one of user {user_id}"));
                return Ok(BTreeMap::new());
            }
            Some(hash)
        }
        None => existing.as_ref().and_then(|row| text_of(row, "loginKey")),
    };
    let app_password_id = value_of("appPasswordId");
    if let Some(id) = &app_password_id {
        let owner = facade
            .find("moqui.security.UserAppPassword")?
            .eq("appPasswordId", Value::string(id))
            .one()?
            .and_then(|row| text_of(&row, "userId"));
        if owner.as_deref() != Some(user_id.as_str()) {
            add_error(format!("app password {id} is not one of user {user_id}"));
            return Ok(BTreeMap::new());
        }
    }
    if login_key.is_none() && app_password_id.is_none() {
        add_error("a client needs a credential: an app password of its user, or a login key of its user");
        return Ok(BTreeMap::new());
    }
    let scopes: Vec<String> = value_of("scopes")
        .map(|text| {
            text.split(',')
                .map(str::trim)
                .filter(|scope| !scope.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if let Some(scope) = scopes.iter().find(|scope| !SCOPES.contains(&scope.as_str())) {
        add_error(format!("scope {scope} is not a2a, mcp or gateway"));
        return Ok(BTreeMap::new());
    }
    if scopes.iter().any(|scope| scope == "gateway") {
        for (field, value) in [("loginKey", &login_key), ("appPasswordId", &app_password_id)] {
            let Some(value) = value else { continue };
            let other = facade
                .find(LLM_API_CLIENT)?
                .eq(field, Value::string(value))
                .list()?
                .iter()
                .find(|row| has_gateway_scope(row) && text_of(row, "clientId") != client_id)
                .and_then(|row| text_of(row, "clientId"));
            if let Some(other) = other {
                add_error(format!(
                    "client {other} already has the gateway scope for this credential; one credential may have one gateway client"
                ));
                return Ok(BTreeMap::new());
            }
        }
    }
    let creating = existing.is_none();
    let mut row = match existing {
        Some(row) => row,
        None => {
            let mut row = facade.make_value(LLM_API_CLIENT)?;
            match &client_id {
                Some(id) => row.set("clientId", Value::string(id)),
                None => row.set_sequenced_id_primary(facade)?,
            }
            row.set("createdDate", moqui_core::user::now_value());
            row
        }
    };
    row.set("userId", Value::string(&user_id));
    row.set("loginKey", login_key.map_or(Value::Null, Value::string));
    row.set("appPasswordId", app_password_id.map_or(Value::Null, Value::string));
    row.set("scopes", Value::string(scopes.join(",")));
    for field in [
        "description",
        "allowedAgents",
        "allowedAliases",
        "dailyTokens",
        "dailyCost",
        "requestsPerMinute",
        "disabled",
    ] {
        if parameters.contains_key(field) {
            row.set(field, param(parameters, field).map_or(Value::Null, Value::string));
        }
    }
    if creating {
        row.create(facade)?;
    } else {
        row.update(facade)?;
    }
    let id = row.get("clientId").map(to_plain_string).unwrap_or_default();
    Ok(BTreeMap::from([("clientId".to_string(), Value::string(id))]))
}

#[cfg(test)]
mod tests;
