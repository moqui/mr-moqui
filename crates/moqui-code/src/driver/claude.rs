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

//! The Claude driver (plans/agent-code/03-Providers.md section 5): the `claude` CLI in stream-JSON mode both ways,
//! with no Node runtime (open decision O3).
//!
//! ```text
//! claude -p --input-format stream-json --output-format stream-json --verbose --include-partial-messages
//!        --permission-prompt-tool stdio --permission-mode <mode> [--model <id>] [--resume <session>] [launch args]
//! ```
//!
//! | Way | Line |
//! |---|---|
//! | in | `{"type":"user","message":{"role":"user","content":[{"type":"text","text":..}]}}`: a turn, or a steer while one runs |
//! | in | `{"type":"control_request","request_id":..,"request":{"subtype":"interrupt"}}` |
//! | in | `{"type":"control_response","response":{"subtype":"success","request_id":..,"response":{"behavior":"allow"\|"deny",..}}}` |
//! | out | `system` `init` (the session id is the native thread), `stream_event` (text deltas), `assistant` (text, thinking, tool use), `user` (tool results), `control_request` `can_use_tool` (an approval), `result` (the turn's end and usage) |
//!
//! Approvals come over stdio (`--permission-prompt-tool stdio`, as the Agent SDK asks for them), so no MCP permission
//! tool is needed for them. `CLAUDE_CONFIG_DIR` is the account home; `CLAUDE_CODE_ENABLE_TODO_TOOLS=1` as T3.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};

use super::{
    Capabilities, Decision, DriverError, DriverKind, HarnessDriver, HarnessEvent, OpenSession, RuntimeMode,
    SessionRuntime, TurnEnd,
};
use crate::host::{HarnessProcess, LaunchSpec, Line, ProcessHost, Recv};

/// The Claude driver.
#[derive(Debug, Default)]
pub struct ClaudeDriver;

/// The `--permission-mode` of a runtime mode.
#[must_use]
pub fn permission_mode(mode: RuntimeMode) -> &'static str {
    match mode {
        RuntimeMode::Supervised => "default",
        RuntimeMode::AutoAcceptEdits => "acceptEdits",
        RuntimeMode::FullAccess => "bypassPermissions",
        RuntimeMode::Plan => "plan",
    }
}

/// The launch arguments of `open`.
#[must_use]
pub fn launch_args(open: &OpenSession) -> Vec<String> {
    let mut args: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--replay-user-messages",
        "--permission-prompt-tool",
        "stdio",
        "--permission-mode",
        permission_mode(open.mode),
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    if let Some(model) = open.chosen_model() {
        args.extend(["--model".to_string(), model.to_string()]);
    }
    if let Some(resume) = &open.resume {
        args.extend(["--resume".to_string(), resume.clone()]);
        if let Some(at) = &open.resume_at {
            args.extend(["--resume-session-at".to_string(), at.clone()]);
        }
    }
    args.extend(open.launch_args.iter().cloned());
    args
}

/// The process to start for `open`.
#[must_use]
pub fn launch_spec(open: &OpenSession) -> LaunchSpec {
    let mut env = vec![("CLAUDE_CODE_ENABLE_TODO_TOOLS".to_string(), "1".to_string())];
    env.extend(open.env.iter().cloned());
    LaunchSpec {
        program: open
            .program
            .clone()
            .unwrap_or_else(|| PathBuf::from(DriverKind::Claude.binary())),
        args: launch_args(open),
        cwd: open.cwd.clone(),
        env,
        pass_env: vec![],
    }
}

/// The input line of a user message.
#[must_use]
pub fn user_line(text: &str) -> String {
    json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}}).to_string()
}

/// The answer to a `can_use_tool` request.
#[must_use]
pub fn decision_line(request_id: &str, input: &Value, decision: &Decision) -> String {
    let response = match decision {
        Decision::Allow => json!({"behavior": "allow", "updatedInput": input}),
        Decision::AllowForSession => {
            json!({"behavior": "allow", "updatedInput": input, "updatedPermissions": []})
        }
        Decision::Deny(message) => json!({"behavior": "deny", "message": message}),
    };
    json!({"type": "control_response", "response": {"subtype": "success", "request_id": request_id, "response": response}})
        .to_string()
}

/// Reads stream-JSON output lines into [`HarnessEvent`]s.
#[derive(Debug, Default)]
pub struct Parser {
    message_id: Option<String>,
    /// The request id of the interrupt asked for in this turn. Its success, or the turn's `result`, ends the turn
    /// as interrupted.
    pub interrupt: Option<String>,
    /// A turn is open: it has not been reported done.
    pub open: bool,
    /// The user lines sent that the CLI has not echoed yet (`--replay-user-messages`). The CLI echoes a line when it
    /// takes it: a steer echoed before the `result` joined the turn, and that one `result` ends both. A line still not
    /// echoed at a `result` waits in the CLI and runs next, so the turn goes on.
    pub unechoed: usize,
    /// The input of each approval that waits, by request id (Claude wants it back on an allow).
    pub waiting: BTreeMap<String, Value>,
    /// The `uuid` of the last assistant line of this turn: the cursor a rollback resumes at.
    pub last_uuid: Option<String>,
    /// The message id of the last assistant line and how many content blocks its lines had. The CLI sends each
    /// block of one message as its own line, so a block's ref counts the blocks before it, as the stream index does.
    blocks: Option<(String, usize)>,
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

impl Parser {
    /// The events of one output line.
    pub fn parse(&mut self, line: &str) -> Vec<HarnessEvent> {
        if line.trim().is_empty() {
            return Vec::new();
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return vec![HarnessEvent::Protocol {
                message: "a line that is not JSON".to_string(),
            }];
        };
        match value.get("type").and_then(Value::as_str).unwrap_or("") {
            "system" if value.get("subtype").and_then(Value::as_str) == Some("init") => {
                let mut events = vec![HarnessEvent::SessionState {
                    state: "ready".to_string(),
                    model: text(&value, "model"),
                }];
                if let Some(session) = text(&value, "session_id") {
                    events.push(HarnessEvent::ThreadState { native_ref: session });
                }
                events
            }
            "stream_event" => self.stream_event(value.get("event").unwrap_or(&Value::Null)),
            "assistant" => {
                if let Some(uuid) = text(&value, "uuid") {
                    self.last_uuid = Some(uuid);
                }
                self.assistant(value.get("message").unwrap_or(&Value::Null))
            }
            "user" if value.get("isReplay").and_then(Value::as_bool) == Some(true) => {
                self.unechoed = self.unechoed.saturating_sub(1);
                Vec::new()
            }
            "user" => tool_results(value.get("message").unwrap_or(&Value::Null)),
            "control_request" => self.control_request(&value),
            "result" => self.result(&value),
            "control_response" => self.control_response(&value),
            // keep_alive and types added later
            _ => Vec::new(),
        }
    }

    fn stream_event(&mut self, event: &Value) -> Vec<HarnessEvent> {
        match event.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                self.message_id = event.get("message").and_then(|m| text(m, "id"));
                Vec::new()
            }
            Some("content_block_delta") => {
                let delta = event.get("delta").unwrap_or(&Value::Null);
                if delta.get("type").and_then(Value::as_str) != Some("text_delta") {
                    return Vec::new();
                }
                let index = event.get("index").and_then(Value::as_u64).unwrap_or(0);
                match (&self.message_id, text(delta, "text")) {
                    (Some(id), Some(text)) => vec![HarnessEvent::MessageDelta {
                        item_ref: format!("{id}:{index}"),
                        text,
                    }],
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    fn assistant(&mut self, message: &Value) -> Vec<HarnessEvent> {
        let id = text(message, "id").unwrap_or_default();
        let Some(blocks) = message.get("content").and_then(Value::as_array) else {
            return Vec::new();
        };
        let base = match &self.blocks {
            Some((last, count)) if *last == id => *count,
            _ => 0,
        };
        self.blocks = Some((id.clone(), base + blocks.len()));
        let mut events = Vec::new();
        for (index, block) in blocks.iter().enumerate() {
            let item_ref = format!("{id}:{}", base + index);
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    if let Some(text) = text(block, "text") {
                        events.push(HarnessEvent::MessageDone { item_ref, text });
                    }
                }
                Some("thinking") => {
                    // a redacted or empty thinking block has no text to keep
                    if let Some(text) = text(block, "thinking").filter(|text| !text.is_empty()) {
                        events.push(HarnessEvent::ReasoningDone { item_ref, text });
                    }
                }
                Some("tool_use") => events.push(HarnessEvent::ToolCall {
                    item_ref: text(block, "id").unwrap_or(item_ref),
                    name: text(block, "name").unwrap_or_default(),
                    input: block.get("input").cloned().unwrap_or(Value::Null),
                }),
                _ => {}
            }
        }
        events
    }

    fn control_request(&mut self, value: &Value) -> Vec<HarnessEvent> {
        let request = value.get("request").unwrap_or(&Value::Null);
        let (Some(id), Some("can_use_tool")) = (
            text(value, "request_id"),
            request.get("subtype").and_then(Value::as_str),
        ) else {
            return Vec::new();
        };
        let input = request.get("input").cloned().unwrap_or(Value::Null);
        self.waiting.insert(id.clone(), input.clone());
        vec![HarnessEvent::Approval {
            request_ref: id,
            tool: text(request, "tool_name").unwrap_or_default(),
            input,
        }]
    }

    /// A user line was sent: a new turn, or a steer of the open one.
    pub fn user_sent(&mut self) {
        self.unechoed += 1;
        self.open = true;
    }

    /// The CLI's answer to our interrupt: on success the turn ends now, and its late `result` is not a turn end.
    fn control_response(&mut self, value: &Value) -> Vec<HarnessEvent> {
        let response = value.get("response").unwrap_or(&Value::Null);
        if self.interrupt.is_none() || text(response, "request_id") != self.interrupt {
            return Vec::new();
        }
        if response.get("subtype").and_then(Value::as_str) != Some("success") {
            self.interrupt = None;
            return Vec::new();
        }
        if !self.open {
            return Vec::new();
        }
        self.end(TurnEnd::Interrupted, None)
    }

    fn end(&mut self, reason: TurnEnd, detail: Option<String>) -> Vec<HarnessEvent> {
        self.open = false;
        self.interrupt = None;
        self.message_id = None;
        self.waiting.clear();
        vec![HarnessEvent::TurnDone { reason, detail }]
    }

    fn result(&mut self, value: &Value) -> Vec<HarnessEvent> {
        let mut events = Vec::new();
        if let Some(usage) = value.get("usage") {
            let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
            events.push(HarnessEvent::Usage {
                input_tokens: count("input_tokens")
                    + count("cache_read_input_tokens")
                    + count("cache_creation_input_tokens"),
                output_tokens: count("output_tokens"),
                cost_usd: value.get("total_cost_usd").and_then(Value::as_f64),
            });
        }
        let subtype = value.get("subtype").and_then(Value::as_str).unwrap_or("");
        let is_error = value.get("is_error").and_then(Value::as_bool).unwrap_or(false);
        let detail = text(value, "result");
        if !self.open || (self.unechoed > 0 && self.interrupt.is_none()) {
            // the late result of an interrupted turn, or a user line still waits in the CLI and runs next
            return events;
        }
        let reason = if self.interrupt.is_some() {
            TurnEnd::Interrupted
        } else if subtype == "error_max_turns" {
            TurnEnd::MaxTurns
        } else if is_error && detail.as_deref().is_some_and(is_usage_limit) {
            TurnEnd::UsageLimit
        } else if is_error || subtype.starts_with("error") {
            TurnEnd::Failed
        } else {
            TurnEnd::Completed
        };
        events.extend(self.end(reason, detail));
        events
    }
}

/// Whether a failed turn's text says the account's usage limit was reached.
#[must_use]
pub fn is_usage_limit(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.contains("usage limit") || text.contains("limit reached") || text.contains("rate limit")
}

fn tool_results(message: &Value) -> Vec<HarnessEvent> {
    let Some(blocks) = message.get("content").and_then(Value::as_array) else {
        return Vec::new();
    };
    blocks
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("tool_result"))
        .map(|block| HarnessEvent::ToolResult {
            item_ref: text(block, "tool_use_id").unwrap_or_default(),
            output: block.get("content").cloned().unwrap_or(Value::Null),
            is_error: block.get("is_error").and_then(Value::as_bool).unwrap_or(false),
        })
        .collect()
}

/// A Claude session on its process.
pub struct ClaudeSession {
    host: ProcessHost,
    open: OpenSession,
    /// The last assistant `uuid` of each turn this process ran, in order (`None` for a turn with no answer).
    cursors: Vec<Option<String>>,
    process: Option<HarnessProcess>,
    parser: Parser,
    queue: VecDeque<HarnessEvent>,
    native_ref: Option<String>,
    turn_active: bool,
    next_request: u64,
    exited: bool,
}

impl HarnessDriver for ClaudeDriver {
    fn kind(&self) -> DriverKind {
        DriverKind::Claude
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            resume_after_restart: true,
            active_steering: true,
            text_deltas: true,
            approvals: true,
            interrupt: true,
            rollback: true,
            fork: false,
            plan_mode: true,
        }
    }

    fn open_session(&self, open: OpenSession, host: &ProcessHost) -> Result<Box<dyn SessionRuntime>, DriverError> {
        let process = host.spawn(&launch_spec(&open), &open.session_id)?;
        Ok(Box::new(ClaudeSession {
            host: host.clone(),
            cursors: Vec::new(),
            process: Some(process),
            parser: Parser::default(),
            queue: VecDeque::new(),
            // the CLI names the session in its init line, which comes with the first turn; a resume keeps the id
            native_ref: open.resume.clone(),
            open,
            turn_active: false,
            next_request: 1,
            exited: false,
        }))
    }
}

impl ClaudeSession {
    fn send(&mut self, line: &str) -> Result<(), DriverError> {
        let process = self
            .process
            .as_mut()
            .ok_or(DriverError::Io("the session is stopped".to_string()))?;
        process.send_line(line).map_err(DriverError::from)
    }

    fn take(&mut self, events: Vec<HarnessEvent>) {
        for event in events {
            match &event {
                HarnessEvent::ThreadState { native_ref } => self.native_ref = Some(native_ref.clone()),
                HarnessEvent::TurnDone { .. } => {
                    self.turn_active = false;
                    self.cursors.push(self.parser.last_uuid.take());
                }
                _ => {}
            }
            self.queue.push_back(event);
        }
    }
}

impl SessionRuntime for ClaudeSession {
    fn start_turn(&mut self, text: &str) -> Result<(), DriverError> {
        if self.turn_active {
            return Err(DriverError::TurnActive);
        }
        self.send(&user_line(text))?;
        self.parser.user_sent();
        self.turn_active = true;
        Ok(())
    }

    fn steer_turn(&mut self, text: &str) -> Result<(), DriverError> {
        if !self.turn_active {
            return Err(DriverError::NoTurn);
        }
        // the CLI takes a user line during a turn after the running tool calls, as T3's steer
        self.send(&user_line(text))?;
        self.parser.user_sent();
        Ok(())
    }

    fn interrupt_turn(&mut self) -> Result<(), DriverError> {
        if !self.turn_active {
            return Err(DriverError::NoTurn);
        }
        let id = format!("moqui-{}", self.next_request);
        self.next_request += 1;
        self.send(
            &json!({"type": "control_request", "request_id": id, "request": {"subtype": "interrupt"}}).to_string(),
        )?;
        self.parser.interrupt = Some(id);
        Ok(())
    }

    fn respond(&mut self, request_ref: &str, decision: &Decision) -> Result<(), DriverError> {
        let input = self
            .parser
            .waiting
            .remove(request_ref)
            .ok_or_else(|| DriverError::UnknownRequest(request_ref.to_string()))?;
        self.send(&decision_line(request_ref, &input, decision))
    }

    fn next_event(&mut self, timeout: Duration) -> Option<HarnessEvent> {
        loop {
            if let Some(event) = self.queue.pop_front() {
                return Some(event);
            }
            if self.exited {
                return None;
            }
            let recv = self.process.as_ref()?.recv(timeout);
            match recv {
                Recv::Line(Line::Text(line)) => {
                    let events = self.parser.parse(&line);
                    self.take(events);
                }
                Recv::Line(Line::TooLong) => self.take(vec![HarnessEvent::Protocol {
                    message: "a line over the size limit was dropped".to_string(),
                }]),
                Recv::Timeout => return None,
                Recv::Closed => {
                    self.exited = true;
                    let mut events = Vec::new();
                    if self.turn_active {
                        // settle the turn on every terminal path
                        events.push(HarnessEvent::TurnDone {
                            reason: TurnEnd::Failed,
                            detail: Some("the harness ended during the turn".to_string()),
                        });
                    }
                    let code = self
                        .process
                        .take()
                        .and_then(HarnessProcess::stop)
                        .and_then(|status| status.code());
                    events.push(HarnessEvent::Exited { code });
                    self.take(events);
                }
            }
        }
    }

    /// The SDK's `resumeSessionAt`: stop the process and start it again on the same session, cut after the last
    /// answer of the turn that stays. Only the turns of this process have cursors.
    fn rollback(&mut self, turns: usize) -> Result<(), DriverError> {
        if self.turn_active {
            return Err(DriverError::TurnActive);
        }
        if turns == 0 {
            return Ok(());
        }
        let keep = self
            .cursors
            .len()
            .checked_sub(turns)
            .ok_or(DriverError::Unsupported("a rollback past the turns of this process"))?;
        let at = self.cursors[..keep].iter().rev().find_map(Clone::clone);
        if keep > 0 && at.is_none() {
            return Err(DriverError::Unsupported("a rollback with no answer to resume at"));
        }
        let session = self.native_ref.clone();
        if let Some(process) = self.process.take() {
            process.stop();
        }
        let mut open = self.open.clone();
        // with nothing left to keep, the thread starts again empty
        open.resume = at.as_ref().and(session);
        open.resume_at = at;
        self.process = Some(self.host.spawn(&launch_spec(&open), &open.session_id)?);
        self.native_ref = open.resume.clone();
        self.open = open;
        self.parser = Parser::default();
        self.queue.clear();
        self.cursors.truncate(keep);
        self.exited = false;
        Ok(())
    }

    fn native_thread_ref(&self) -> Option<&str> {
        self.native_ref.as_deref()
    }

    fn turn_active(&self) -> bool {
        self.turn_active
    }

    fn stop(mut self: Box<Self>) {
        if let Some(process) = self.process.take() {
            process.stop();
        }
    }
}

#[cfg(all(test, unix))]
#[path = "claude_tests.rs"]
mod tests;
