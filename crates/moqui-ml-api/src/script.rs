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

//! A chat script's `generate` read as the reply (plans/archive/Candle-Vulkan.md §6, RH2; docs/ai/Built-In-Models.md): what the
//! server's local protocol (moqui-llm `local::chat`) and the helper's serve mode both read of a chat model's tokens and
//! of the script's answer, so the two read them alike.
//!
//! - **The text** ([`ScriptText`]): the tokens read by [`ToolText`] for the model's template family (its `info`'s
//!   `tool_format`), calls read only when the generate's options offer tools, each call given an id ([`CallIds`]).
//! - **The answer** ([`Generated`]): the script's text, finish and usage; a `stop` after a call is `tool_calls`
//!   ([`ScriptText::finish_reason`]), and a finish reason is the API's by [`finish_of`].

use serde_json::Value as Json;

use crate::answer::{Event, Finish, Usage};
use crate::tool_text::{Piece, ToolFormat, ToolText};

/// What a chat script's `generate` answered: `{text, finish, usage: {input, cached, output, reasoning}, timings:
/// {first_token_ms}}`, each missing part empty (a finish of `stop`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Generated {
    pub text: String,
    /// `stop`, `length` or `context_overflow` (a prompt that leaves no room).
    pub finish: String,
    pub input: u64,
    /// Of the input, what the conversation's kept cache had.
    pub cached: u64,
    pub output: u64,
    /// Of the output, the reasoning's.
    pub reasoning: u64,
    pub first_token_ms: Option<u64>,
}

impl Generated {
    /// The script's result.
    pub fn of(result: &Json) -> Generated {
        let count = |path: &str| result.pointer(path).and_then(Json::as_u64).unwrap_or(0);
        Generated {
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
            first_token_ms: result.pointer("/timings/first_token_ms").and_then(Json::as_u64),
        }
    }

    /// Its usage as the API's (the engine writes no cache apart from reading it).
    pub fn usage(&self) -> Usage {
        Usage {
            input: self.input,
            cached_input: self.cached,
            cache_write: 0,
            output: self.output,
            reasoning: self.reasoning,
        }
    }
}

/// A finish reason (a script's, after [`ScriptText::finish_reason`]) as the API's: `tool_calls`, `length` (or
/// `max_tokens`), `content_filter`, `refusal`; any other is a stop. A `context_overflow` is the caller's to answer as
/// an error before this.
pub fn finish_of(reason: &str) -> Finish {
    match reason {
        "tool_calls" | "function_call" => Finish::ToolCalls,
        "length" | "max_tokens" => Finish::Length,
        "content_filter" => Finish::ContentFilter,
        "refusal" => Finish::Refusal,
        _ => Finish::Stop,
    }
}

/// The names of the tools a generate's options offer (`options.tools`, as Chat Completions lists them).
pub fn offered_tools(options: &Json) -> Vec<String> {
    options
        .get("tools")
        .and_then(Json::as_array)
        .map(|tools| {
            tools
                .iter()
                .filter_map(|tool| tool.get("function").unwrap_or(tool).get("name")?.as_str())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The ids of a reply's calls: `call_<prefix>_<n>`, the prefix differing from reply to reply.
#[derive(Clone, Debug)]
pub struct CallIds {
    prefix: String,
    next: u32,
}

impl Default for CallIds {
    fn default() -> Self {
        Self::new()
    }
}

impl CallIds {
    /// A prefix of the time's low 48 bits of nanoseconds, in hex.
    pub fn new() -> Self {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos() & 0xffff_ffff_ffff);
        Self {
            prefix: format!("{now:x}"),
            next: 0,
        }
    }

    /// The prefix, which a reply's own id may carry too.
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// The next call's index in the reply and its id.
    pub fn next_call(&mut self) -> (u32, String) {
        let index = self.next;
        self.next += 1;
        (index, format!("call_{}_{index}", self.prefix))
    }
}

/// A chat script's tokens read as they stream into text, reasoning and calls ([`ToolText`]).
#[derive(Debug)]
pub struct ScriptText {
    parser: ToolText,
}

impl ScriptText {
    /// For a generate with `options` (the tools it offers) to a model whose template writes calls as `format` (its
    /// `info`'s `tool_format`); with no tools offered no call is read, whatever the format.
    pub fn new(format: Option<&str>, options: &Json) -> Self {
        let tools = offered_tools(options);
        let format = if tools.is_empty() && !matches!(format, Some("atem" | "mistral")) {
            ToolFormat::Hermes
        } else {
            ToolFormat::of(format)
        };
        let mut parser = ToolText::new(format, tools).with_schemas(options.get("tools"));
        parser.schema = !options["schema"].is_null();
        Self { parser }
    }

    /// More of the model's text.
    pub fn push(&mut self, text: &str, out: &mut Vec<Piece>) {
        self.parser.push(text, out);
    }

    /// The end of the text: what is held given out.
    pub fn finish(&mut self, out: &mut Vec<Piece>) {
        self.parser.finish(out);
    }

    /// The calls read so far.
    pub fn calls(&self) -> usize {
        self.parser.calls()
    }

    /// The finish the reply gives for the script's: `tool_calls` for a `stop` after a call, else the script's.
    pub fn finish_reason<'a>(&self, script: &'a str) -> &'a str {
        if self.calls() > 0 && script == "stop" {
            "tool_calls"
        } else {
            script
        }
    }
}

/// `pieces` as the API's events, each call given the next of `ids`.
pub fn events(pieces: Vec<Piece>, ids: &mut CallIds, out: &mut Vec<Event>) {
    for piece in pieces {
        match piece {
            Piece::Text(text) => out.push(Event::Text(text)),
            Piece::Reasoning(text) => out.push(Event::Reasoning(text)),
            Piece::Call { name, arguments } => {
                let (_, id) = ids.next_call();
                out.push(Event::ToolStart { id, name });
                out.push(Event::ToolArgs(arguments));
                out.push(Event::ToolEnd);
            }
        }
    }
}

#[cfg(test)]
#[path = "script_tests.rs"]
mod tests;
