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

//! OpenAI's API for the built-in engine's models (plans/archive/Candle-Vulkan.md §6, "One translation"; docs/ai/Gateway.md):
//! what the server's gateway (moqui-llm `gateway`) and the helper's serve mode both speak, implemented once. No engine,
//! no framework and no transport: a caller hands it a request's bytes or fields and the engine's events, and sends what
//! it gives back.
//!
//! - **Requests** ([`request::prepare`]): a Chat Completions, Responses, embeddings or speech body checked against its
//!   allowlist ([`request::Kind::fields`]) into a [`request::Request`]; a transcription form's parts
//!   ([`audio::check_parts`], [`audio::read_transcription`]) into the same; a rerank body ([`rerank::read`]).
//! - **Chat** ([`chat`]): a request's fields read into an [`chat::Ask`] (the messages as a chat script takes them, the
//!   tools, the tool choice, a response schema, the sampling), within the bounds, and the local protocol's chat body
//!   ([`chat::body`]).
//! - **Answers** ([`answer`]): the engine's [`Event`]s shaped into the reply's pieces ([`answer::Shaper`]) and written
//!   as Chat Completions' message or chunks ([`answer::chat_whole`], [`answer::ChatChunks`]) or Responses' output or
//!   events ([`answer::ResponseEvents`]); embeddings ([`embeddings::answer`]), transcripts
//!   ([`audio::transcript_json`]), rerank results ([`rerank::answer`]) and the model list ([`models`]).
//! - **Tool calls in text** ([`tool_text::ToolText`]): a chat model's text read into text, reasoning and calls per
//!   template family as it streams.
//! - **A chat script's reply** ([`script`]): its tokens read into the API's events and its answer into the usage and
//!   the finish, as the server's local protocol and the helper's serve mode both read them.
//! - **Making images** ([`making`]): the request's bounds, and the PNG that says a model made it.
//! - **Refusals** are [`ApiError`]s, OpenAI's error shape with its status.
//! - **Bounds**: the crate holds a request's content to its bounds (the messages, the prompt's characters, the tools
//!   and schemas, the inputs, the documents, a form's parts); the size of the body read is the caller's to limit before
//!   it hands the body here.

use serde_json::{json, Value as Json};

pub mod answer;
pub mod audio;
pub mod chat;
pub mod edits;
pub mod embeddings;
mod images;
pub mod making;
pub mod models;
pub mod request;
pub mod rerank;
pub mod script;
pub mod tool_text;

pub use answer::{Event, Finish, Usage};

/// A refusal in OpenAI's shape: its HTTP status and `{"error": {"message", "type", "param", "code"}}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiError {
    pub status: u16,
    /// The error's `type` (`invalid_request_error`, `server_error`).
    pub kind: String,
    pub code: Option<String>,
    pub param: Option<String>,
    pub message: String,
}

impl ApiError {
    pub fn new(status: u16, kind: &str, code: Option<&str>, param: Option<&str>, message: &str) -> Self {
        Self {
            status,
            kind: kind.to_string(),
            code: code.map(str::to_string),
            param: param.map(str::to_string),
            message: message.to_string(),
        }
    }

    /// A 400 `invalid_request_error` of `code`, naming the parameter at fault.
    pub fn invalid(param: Option<&str>, code: &str, message: &str) -> Self {
        Self::new(400, "invalid_request_error", Some(code), param, message)
    }

    /// The error's body.
    pub fn json(&self) -> Json {
        error_json(&self.kind, self.code.as_deref(), self.param.as_deref(), &self.message)
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.status, self.message)
    }
}

impl std::error::Error for ApiError {}

/// An error body in OpenAI's shape: `{"error": {"message", "type", "param", "code"}}`.
pub fn error_json(kind: &str, code: Option<&str>, param: Option<&str>, message: &str) -> Json {
    json!({"error": {"message": message, "type": kind, "param": param, "code": code}})
}

/// A number that differs from call to call: the time's nanoseconds and a process-wide count, for the ids of answers
/// and calls (and a caller's multipart boundaries).
pub fn serial() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos() as u64);
    now ^ NEXT
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

/// The time now, in seconds since the epoch.
pub(crate) fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(i64::MAX))
}

/// A short id of `prefix`.
pub(crate) fn new_id(prefix: &str) -> String {
    format!("{prefix}{:016x}", serial())
}

/// Lowercase hex of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}
