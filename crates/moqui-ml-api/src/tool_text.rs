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

//! A chat model's text read into text, reasoning and tool calls as it streams (plans/archive/Machine-Learning.md §2.11,
//! D41; docs/ai/Built-In-Models.md): [`ToolText`], per template family (a chat script's `info(model).tool_format`), as
//! the endpoint protocols decode theirs, and only when tools were offered: Hermes' and Qwen's
//! `<tool_call>{"name": ..., "arguments": ...}</tool_call>`, or Qwen's XML inside the same tags
//! (`<function=name><parameter=p>value</parameter></function>`, Qwen3-Coder's and Qwen4's), anywhere in the reply (an
//! unclosed one at the end read too), and for Llama 3's format alone its JSON reply (`<|python_tag|>`, or a reply that
//! is a JSON object with a `name` that is an offered tool's and `parameters` or `arguments`, several separated by `;`).
//! A reply of JSON that is not such a call is text. A Qwen3 `<think>…</think>` is reasoning. A call's arguments given
//! as a JSON string are read as the object it holds.

mod atem;

use serde_json::{json, Map, Value as Json};

/// A piece of a reply.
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
const MISTRAL_CALL: &str = "[TOOL_CALLS]";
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
    /// Muse Glimmer recipients and ATEM calls.
    Atem,
    /// NemoChonk's `[THINK]` and `[TOOL_CALLS]name[ARGS]{...}`.
    Mistral,
}

impl ToolFormat {
    /// The format a script names (`llama3`), Hermes' otherwise.
    pub fn of(name: Option<&str>) -> ToolFormat {
        match name {
            Some("atem") => ToolFormat::Atem,
            Some("mistral") => ToolFormat::Mistral,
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
    pub(crate) schema: bool,
    channel: atem::Channel,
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
            schema: false,
            channel: atem::Channel::default(),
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
                        .filter(|(_, schema)| {
                            if self.format == ToolFormat::Atem {
                                atem::string_parameter(schema)
                            } else {
                                schema.get("type").and_then(Json::as_str) == Some("string")
                            }
                        })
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
        // NemoChonk's schema grammar masks the first token too. Bracketed words inside that JSON
        // are data, even when they spell a thought or tool marker.
        if self.schema && self.format == ToolFormat::Mistral {
            self.text(text, out);
            return;
        }
        self.buffer.push_str(text);
        if self.format == ToolFormat::Atem {
            self.atem(false, out);
        } else {
            self.scan(false, out);
        }
    }

    /// The end of the text: what is held is given out (an unclosed call read as far as it goes).
    pub fn finish(&mut self, out: &mut Vec<Piece>) {
        if self.format == ToolFormat::Atem {
            self.atem(true, out);
            return;
        }
        self.scan(true, out);
        match self.state {
            State::Call if self.format == ToolFormat::Mistral => {
                let body = std::mem::take(&mut self.buffer);
                if !self.mistral_calls(&body, out) {
                    self.text(&format!("{MISTRAL_CALL}{body}"), out);
                }
            }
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
        let mistral = self.format == ToolFormat::Mistral;
        let (think_open, think_close, tool_open) = if mistral {
            ("[THINK]", "[/THINK]", MISTRAL_CALL)
        } else {
            (THINK_OPEN, THINK_CLOSE, TOOL_OPEN)
        };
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
                    let calls = (self.format == ToolFormat::Hermes || mistral) && !self.tools.is_empty();
                    let tags: &[&str] = if calls { &[tool_open, think_open] } else { &[think_open] };
                    let found = [(tool_open, State::Call), (think_open, State::Think)]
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
                    if let Some(at) = self.buffer.find(think_close) {
                        let thought: String = self.buffer[..at].to_string();
                        self.buffer.drain(..at + think_close.len());
                        self.reasoning(&thought, out);
                        self.trim_next = true;
                        self.state = State::Text;
                        continue;
                    }
                    let keep = if end {
                        0
                    } else {
                        partial_tag(&self.buffer, &[think_close])
                    };
                    let emit = self.buffer.len() - keep;
                    if emit > 0 {
                        let piece: String = self.buffer.drain(..emit).collect();
                        self.reasoning(&piece, out);
                    }
                    return;
                }
                // Mistral has no close tag. Read its complete sequence of calls at the end.
                State::Call if mistral => return,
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

    /// Each JSON object ends a call. Parse it before looking for the next marker, which can itself
    /// occur inside a string. A malformed or truncated sequence must not execute a partial set of calls.
    fn mistral_calls(&mut self, mut body: &str, out: &mut Vec<Piece>) -> bool {
        let mut pieces = Vec::new();
        loop {
            let Some((name, args)) = body.split_once("[ARGS]") else {
                return false;
            };
            let name = name.trim().to_string();
            if !self.tools.contains(&name) {
                return false;
            }
            let mut values = serde_json::Deserializer::from_str(args).into_iter::<Json>();
            let Some(Ok(Json::Object(arguments))) = values.next() else {
                return false;
            };
            pieces.push(Piece::Call {
                name,
                arguments: Json::Object(arguments).to_string(),
            });
            let rest = args[values.byte_offset()..].trim();
            if rest.is_empty() {
                break;
            }
            let Some(next) = rest.strip_prefix(MISTRAL_CALL) else {
                return false;
            };
            body = next;
        }
        self.calls += pieces.len();
        out.extend(pieces);
        true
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

#[cfg(test)]
#[path = "tool_text_tests.rs"]
mod tests;
