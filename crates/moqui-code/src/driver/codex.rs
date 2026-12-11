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

//! The Codex driver (plans/agent-code/03-Providers.md section 5): `codex app-server`, JSON-RPC 2.0 over stdio, one
//! JSON object per line, without the `"jsonrpc"` member. `CODEX_HOME` is the account home.
//!
//! | Way | Message |
//! |---|---|
//! | request | `initialize`, then the `initialized` notification; `thread/start` or `thread/resume`; `turn/start`; `turn/steer`; `turn/interrupt`; a rollback: `thread/read`, `thread/turns/list`, `thread/revert` |
//! | notification | `turn/started`, `item/agentMessage/delta`, `item/completed`, `thread/tokenUsage/updated`, `turn/completed`, `error` |
//! | server request | `item/commandExecution/requestApproval`, `item/fileChange/requestApproval`: answered `accept`, `acceptForSession` or `decline` |
//!
//! The handshake runs in `open_session`; notifications that come before a response wait in the queue.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{
    Capabilities, Decision, DriverError, DriverKind, HarnessDriver, HarnessEvent, OpenSession, RuntimeMode,
    SessionRuntime, TurnEnd,
};
use crate::host::{HarnessProcess, LaunchSpec, Line, ProcessHost, Recv};

/// How long the handshake and each request wait for their response.
pub const RESPONSE_WAIT: Duration = Duration::from_secs(30);

/// The Codex driver.
#[derive(Debug, Default)]
pub struct CodexDriver;

/// The `approvalPolicy` and `sandbox` of a runtime mode.
#[must_use]
pub fn policy(mode: RuntimeMode) -> (&'static str, &'static str) {
    match mode {
        RuntimeMode::Supervised => ("untrusted", "workspace-write"),
        RuntimeMode::AutoAcceptEdits => ("on-request", "workspace-write"),
        RuntimeMode::FullAccess => ("never", "danger-full-access"),
        RuntimeMode::Plan => ("untrusted", "read-only"),
    }
}

/// The process to start for `open`.
#[must_use]
pub fn launch_spec(open: &OpenSession) -> LaunchSpec {
    let mut args = vec!["app-server".to_string()];
    args.extend(open.launch_args.iter().cloned());
    LaunchSpec {
        program: open
            .program
            .clone()
            .unwrap_or_else(|| PathBuf::from(DriverKind::Codex.binary())),
        args,
        cwd: open.cwd.clone(),
        env: open.env.clone(),
        pass_env: vec![],
    }
}

/// The `decision` of an approval answer.
#[must_use]
pub fn decision_value(decision: &Decision) -> &'static str {
    match decision {
        Decision::Allow => "accept",
        Decision::AllowForSession => "acceptForSession",
        Decision::Deny(_) => "decline",
    }
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

/// Reads app-server notifications and server requests into [`HarnessEvent`]s.
#[derive(Debug, Default)]
pub struct Parser {
    /// The running turn's id, from `turn/start`'s response or `turn/started`.
    pub turn_id: Option<String>,
    /// The JSON-RPC id of each approval that waits, by its request ref.
    pub waiting: BTreeMap<String, Value>,
    /// The background terminal of each command that runs, by its item ref: `processId` from `item/started`.
    pub terminals: BTreeMap<String, String>,
}

/// One message read: a response to a request of ours, or events.
#[derive(Debug, PartialEq)]
pub enum Message {
    Response { id: u64, result: Result<Value, String> },
    Events(Vec<HarnessEvent>),
}

impl Parser {
    /// Read one output line.
    pub fn parse(&mut self, line: &str) -> Message {
        if line.trim().is_empty() {
            return Message::Events(Vec::new());
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return Message::Events(vec![HarnessEvent::Protocol {
                message: "a line that is not JSON".to_string(),
            }]);
        };
        let method = value.get("method").and_then(Value::as_str);
        let params = value.get("params").unwrap_or(&Value::Null);
        match (value.get("id"), method) {
            (Some(id), None) => {
                let id = id.as_u64().unwrap_or(0);
                let result = match value.get("error") {
                    Some(error) => Err(text(error, "message").unwrap_or_else(|| error.to_string())),
                    None => Ok(value.get("result").cloned().unwrap_or(Value::Null)),
                };
                Message::Response { id, result }
            }
            (Some(id), Some(method)) => Message::Events(self.server_request(id, method, params)),
            (None, Some(method)) => Message::Events(self.notification(method, params)),
            (None, None) => Message::Events(Vec::new()),
        }
    }

    fn server_request(&mut self, id: &Value, method: &str, params: &Value) -> Vec<HarnessEvent> {
        let tool = match method {
            "item/commandExecution/requestApproval" => "commandExecution",
            "item/fileChange/requestApproval" => "fileChange",
            _ => {
                return vec![HarnessEvent::Protocol {
                    message: format!("an unknown server request {method}"),
                }];
            }
        };
        let request_ref = text(params, "itemId").unwrap_or_else(|| id.to_string());
        self.waiting.insert(request_ref.clone(), id.clone());
        vec![HarnessEvent::Approval {
            request_ref,
            tool: tool.to_string(),
            input: params.clone(),
        }]
    }

    fn notification(&mut self, method: &str, params: &Value) -> Vec<HarnessEvent> {
        match method {
            "thread/started" => params
                .get("thread")
                .and_then(|thread| text(thread, "id"))
                .map(|id| vec![HarnessEvent::ThreadState { native_ref: id }])
                .unwrap_or_default(),
            "turn/started" => {
                self.turn_id = params.get("turn").and_then(|turn| text(turn, "id"));
                Vec::new()
            }
            "item/agentMessage/delta" => match (text(params, "itemId"), text(params, "delta")) {
                (Some(item_ref), Some(text)) => vec![HarnessEvent::MessageDelta { item_ref, text }],
                _ => Vec::new(),
            },
            "item/started" => self.started(params.get("item").unwrap_or(&Value::Null)),
            "item/completed" => {
                let value = params.get("item").unwrap_or(&Value::Null);
                if let Some(id) = text(value, "id") {
                    self.terminals.remove(&id);
                }
                item(value)
            }
            "thread/tokenUsage/updated" => {
                let last = params
                    .get("tokenUsage")
                    .and_then(|usage| usage.get("last"))
                    .unwrap_or(&Value::Null);
                let count = |key: &str| last.get(key).and_then(Value::as_u64).unwrap_or(0);
                if last.is_null() {
                    Vec::new()
                } else {
                    vec![HarnessEvent::Usage {
                        input_tokens: count("inputTokens"),
                        output_tokens: count("outputTokens"),
                        cost_usd: None,
                    }]
                }
            }
            "turn/completed" => {
                let turn = params.get("turn").unwrap_or(&Value::Null);
                let error = turn.get("error").filter(|error| !error.is_null());
                let detail = error.and_then(|error| text(error, "message"));
                let reason = match turn.get("status").and_then(Value::as_str) {
                    Some("interrupted") => TurnEnd::Interrupted,
                    Some("failed") if detail.as_deref().is_some_and(super::claude::is_usage_limit) => {
                        TurnEnd::UsageLimit
                    }
                    Some("failed") => TurnEnd::Failed,
                    _ if error.is_some() => TurnEnd::Failed,
                    _ => TurnEnd::Completed,
                };
                self.turn_id = None;
                self.waiting.clear();
                self.terminals.clear();
                vec![HarnessEvent::TurnDone { reason, detail }]
            }
            "error" => vec![HarnessEvent::Protocol {
                message: params
                    .get("error")
                    .and_then(|error| text(error, "message"))
                    .unwrap_or_else(|| params.to_string()),
            }],
            _ => Vec::new(),
        }
    }
}

impl Parser {
    /// A tool item that starts: its call row is written now, so an interrupt mid-tool has a row to end.
    fn started(&mut self, value: &Value) -> Vec<HarnessEvent> {
        let Some(kind @ ("commandExecution" | "fileChange" | "mcpToolCall" | "webSearch")) =
            value.get("type").and_then(Value::as_str)
        else {
            return Vec::new();
        };
        let item_ref = text(value, "id").unwrap_or_default();
        if let Some(process) = text(value, "processId") {
            self.terminals.insert(item_ref.clone(), process);
        }
        vec![HarnessEvent::ToolCall {
            item_ref,
            name: kind.to_string(),
            input: value.clone(),
        }]
    }
}

fn item(item: &Value) -> Vec<HarnessEvent> {
    let item_ref = text(item, "id").unwrap_or_default();
    match item.get("type").and_then(Value::as_str) {
        Some("agentMessage") => vec![HarnessEvent::MessageDone {
            item_ref,
            text: text(item, "text").unwrap_or_default(),
        }],
        Some("reasoning") => {
            let summary = item
                .get("summary")
                .and_then(Value::as_array)
                .map(|parts| parts.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"));
            vec![HarnessEvent::ReasoningDone {
                item_ref,
                text: summary.unwrap_or_default(),
            }]
        }
        Some(kind @ ("commandExecution" | "fileChange" | "mcpToolCall" | "webSearch")) => {
            let failed = matches!(item.get("status").and_then(Value::as_str), Some("failed" | "declined"))
                || item
                    .get("exitCode")
                    .and_then(Value::as_i64)
                    .is_some_and(|code| code != 0);
            vec![
                HarnessEvent::ToolCall {
                    item_ref: item_ref.clone(),
                    name: kind.to_string(),
                    input: item.clone(),
                },
                HarnessEvent::ToolResult {
                    item_ref,
                    output: item.get("aggregatedOutput").cloned().unwrap_or(Value::Null),
                    is_error: failed,
                },
            ]
        }
        _ => Vec::new(),
    }
}

/// A Codex session on its app-server process.
pub struct CodexSession {
    process: Option<HarnessProcess>,
    parser: Parser,
    queue: VecDeque<HarnessEvent>,
    thread_id: String,
    turn_active: bool,
    next_id: u64,
    exited: bool,
}

impl HarnessDriver for CodexDriver {
    fn kind(&self) -> DriverKind {
        DriverKind::Codex
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            resume_after_restart: true,
            active_steering: true,
            text_deltas: true,
            approvals: true,
            interrupt: true,
            rollback: true,
            fork: true,
            plan_mode: true,
        }
    }

    fn open_session(&self, open: OpenSession, host: &ProcessHost) -> Result<Box<dyn SessionRuntime>, DriverError> {
        let process = host.spawn(&launch_spec(&open), &open.session_id)?;
        let mut session = CodexSession {
            process: Some(process),
            parser: Parser::default(),
            queue: VecDeque::new(),
            thread_id: String::new(),
            turn_active: false,
            next_id: 1,
            exited: false,
        };
        session.request(
            "initialize",
            json!({"clientInfo": {"name": "moqui-agent-code", "title": "MR Moqui Agent Code", "version": env!("CARGO_PKG_VERSION")}}),
        )?;
        session.send(&json!({"method": "initialized"}))?;
        let (approval, sandbox) = policy(open.mode);
        let mut params = json!({"cwd": open.cwd, "approvalPolicy": approval, "sandbox": sandbox});
        if let Some(model) = open.chosen_model() {
            params["model"] = json!(model);
        }
        let result = match &open.resume {
            Some(thread) => {
                params["threadId"] = json!(thread);
                session.request("thread/resume", params)?
            }
            None => session.request("thread/start", params)?,
        };
        session.thread_id = result
            .get("thread")
            .and_then(|thread| text(thread, "id"))
            .ok_or_else(|| DriverError::Protocol("the thread response names no thread".to_string()))?;
        Ok(Box::new(session))
    }
}

impl CodexSession {
    fn send(&mut self, message: &Value) -> Result<(), DriverError> {
        let process = self
            .process
            .as_mut()
            .ok_or(DriverError::Io("the session is stopped".to_string()))?;
        process.send_line(&message.to_string()).map_err(DriverError::from)
    }

    /// Send a request and wait for its response; events read on the way go to the queue.
    fn request(&mut self, method: &str, params: Value) -> Result<Value, DriverError> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"id": id, "method": method, "params": params}))?;
        let deadline = Instant::now() + RESPONSE_WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(DriverError::Protocol(format!("no response to {method}")));
            }
            let recv = self
                .process
                .as_ref()
                .ok_or(DriverError::Io("the session is stopped".to_string()))?
                .recv(left);
            match recv {
                Recv::Line(Line::Text(line)) => match self.parser.parse(&line) {
                    Message::Response { id: got, result } if got == id => {
                        return result.map_err(|err| DriverError::Protocol(format!("{method}: {err}")));
                    }
                    Message::Response { .. } => {}
                    Message::Events(events) => self.take(events),
                },
                Recv::Line(Line::TooLong) => {}
                Recv::Timeout => {}
                Recv::Closed => {
                    return Err(DriverError::Io(format!(
                        "the harness ended before it answered {method}"
                    )))
                }
            }
        }
    }

    fn take(&mut self, events: Vec<HarnessEvent>) {
        for event in events {
            if matches!(event, HarnessEvent::TurnDone { .. }) {
                self.turn_active = false;
            }
            self.queue.push_back(event);
        }
    }

    fn input(text: &str) -> Value {
        json!([{"type": "text", "text": text}])
    }
}

impl SessionRuntime for CodexSession {
    fn start_turn(&mut self, message: &str) -> Result<(), DriverError> {
        if self.turn_active {
            return Err(DriverError::TurnActive);
        }
        // active before the request: a fast turn can end while its response is read, and take() then clears it
        self.turn_active = true;
        let result = self.request(
            "turn/start",
            json!({"threadId": self.thread_id, "input": Self::input(message)}),
        );
        let result = result.inspect_err(|_| self.turn_active = false)?;
        if let Some(id) = result.get("turn").and_then(|turn| text(turn, "id")) {
            if self.turn_active {
                self.parser.turn_id = Some(id);
            }
        }
        Ok(())
    }

    fn steer_turn(&mut self, text: &str) -> Result<(), DriverError> {
        let turn = self
            .parser
            .turn_id
            .clone()
            .filter(|_| self.turn_active)
            .ok_or(DriverError::NoTurn)?;
        self.request(
            "turn/steer",
            json!({"threadId": self.thread_id, "expectedTurnId": turn, "input": Self::input(text)}),
        )?;
        Ok(())
    }

    fn interrupt_turn(&mut self) -> Result<(), DriverError> {
        let turn = self
            .parser
            .turn_id
            .clone()
            .filter(|_| self.turn_active)
            .ok_or(DriverError::NoTurn)?;
        self.request("turn/interrupt", json!({"threadId": self.thread_id, "turnId": turn}))?;
        // An interrupt does not stop a command's background terminal; Codex keeps it until told.
        let terminals: Vec<String> = self.parser.terminals.values().cloned().collect();
        for process in terminals {
            self.request(
                "thread/backgroundTerminals/terminate",
                json!({"threadId": self.thread_id, "processId": process}),
            )?;
        }
        Ok(())
    }

    fn respond(&mut self, request_ref: &str, decision: &Decision) -> Result<(), DriverError> {
        let id = self
            .parser
            .waiting
            .remove(request_ref)
            .ok_or_else(|| DriverError::UnknownRequest(request_ref.to_string()))?;
        self.send(&json!({"id": id, "result": {"decision": decision_value(decision)}}))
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
                    if let Message::Events(events) = self.parser.parse(&line) {
                        self.take(events);
                    }
                }
                Recv::Line(Line::TooLong) => self.take(vec![HarnessEvent::Protocol {
                    message: "a line over the size limit was dropped".to_string(),
                }]),
                Recv::Timeout => return None,
                Recv::Closed => {
                    self.exited = true;
                    let mut events = Vec::new();
                    if self.turn_active {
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

    /// T3's revert: read the thread, list its last `turns` turns, and revert to before the oldest of them.
    fn rollback(&mut self, turns: usize) -> Result<(), DriverError> {
        if self.turn_active {
            return Err(DriverError::TurnActive);
        }
        if turns == 0 {
            return Ok(());
        }
        self.request(
            "thread/read",
            json!({"threadId": self.thread_id, "includeTurns": false}),
        )?;
        let listed = self.request(
            "thread/turns/list",
            json!({"threadId": self.thread_id, "cursor": null, "itemsView": "summary", "limit": turns, "sortDirection": "desc"}),
        )?;
        let data = listed
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if data.len() < turns {
            return Err(DriverError::Protocol(format!(
                "the thread has {} turns, not {turns}",
                data.len()
            )));
        }
        let oldest = data
            .last()
            .and_then(|turn| text(turn, "id"))
            .ok_or_else(|| DriverError::Protocol("a listed turn has no id".to_string()))?;
        self.request(
            "thread/revert",
            json!({"threadId": self.thread_id, "beforeTurnId": oldest}),
        )?;
        self.parser.turn_id = None;
        Ok(())
    }

    fn native_thread_ref(&self) -> Option<&str> {
        Some(&self.thread_id)
    }

    fn turn_ref(&self) -> Option<&str> {
        self.parser.turn_id.as_deref()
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
#[path = "codex_tests.rs"]
pub(crate) mod tests;
