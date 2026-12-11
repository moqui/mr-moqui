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

//! The ACP driver (plan 21b-3 §3.5 and §3.7): the Agent Client Protocol, JSON-RPC 2.0 over stdio, one object per
//! line. One driver serves each ACP flavor: Grok (`grok agent stdio`), a Local ACP command and an ACP Registry entry.
//!
//! | Way | Message |
//! |---|---|
//! | request | `initialize`; `session/new` or `session/load`; `session/set_mode`, `session/set_model`; `session/prompt` |
//! | notification to the agent | `session/cancel` |
//! | notification from the agent | `session/update`: message and thought chunks, `tool_call`, `tool_call_update` |
//! | agent request | `session/request_permission`, answered with an option id or `cancelled` |
//!
//! | Rule | Why |
//! |---|---|
//! | `session/prompt` stays open for the whole turn; its response ends the turn | ACP has no turn-completed notification |
//! | The client declares no `fs` and no `terminal` capability and refuses those requests | File writes and commands go through the runner to `code-exec`, not the harness's client (D70) |
//! | The driver never calls `authenticate` | Only a broker route is a credential path (D77); an agent that needs its own login is unavailable |
//! | `session/load` replays history as updates; the driver drops them until the load answers | The mirror has those rows already |
//! | Full access answers each permission with an allow option; auto-edit does so for `edit` tools; plan mode rejects writes | The mode is the client's choice in ACP |
//! | A Kiro command is refused | Kiro returns an access token to the CLI, so the agent could read it (plan 21b-3 §1) |

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::{
    Capabilities, Decision, DriverError, DriverKind, HarnessDriver, HarnessEvent, OpenSession, RuntimeMode,
    SessionRuntime, TurnEnd,
};
use crate::host::{HarnessProcess, LaunchSpec, Line, ProcessHost, Recv};

/// How long the handshake and each request wait for their response.
pub const RESPONSE_WAIT: Duration = Duration::from_secs(30);
/// The ACP protocol version the client speaks.
pub const PROTOCOL_VERSION: i64 = 1;
/// JSON-RPC "method not found".
const NO_METHOD: i64 = -32601;

/// An ACP flavor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    Grok,
    Local,
    Registry,
}

/// The ACP driver of one flavor.
#[derive(Debug)]
pub struct AcpDriver(pub Flavor);

pub static GROK: AcpDriver = AcpDriver(Flavor::Grok);
pub static LOCAL: AcpDriver = AcpDriver(Flavor::Local);
pub static REGISTRY: AcpDriver = AcpDriver(Flavor::Registry);

/// True for a program that runs the Kiro CLI.
#[must_use]
pub fn is_kiro(program: &Path) -> bool {
    program
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("kiro"))
}

/// The process to start for `open`. Grok runs `grok agent stdio`; the other flavors need the instance's program.
///
/// # Errors
///
/// No program for a Local or Registry flavor, or a Kiro command.
pub fn launch_spec(flavor: Flavor, open: &OpenSession) -> Result<LaunchSpec, DriverError> {
    let (program, mut args) = match (flavor, &open.program) {
        (_, Some(program)) if is_kiro(program) => {
            return Err(DriverError::Unsupported(
                "Kiro: its login gives the agent a readable credential (plan 21b-3 §1)",
            ))
        }
        (Flavor::Grok, program) => (
            program.clone().unwrap_or_else(|| PathBuf::from("grok")),
            vec!["agent".to_string(), "stdio".to_string()],
        ),
        (_, Some(program)) => (program.clone(), Vec::new()),
        (_, None) => return Err(DriverError::Protocol("an ACP command needs its program".to_string())),
    };
    if open.launch_args.iter().any(|arg| arg.starts_with("kiro")) {
        return Err(DriverError::Unsupported(
            "Kiro: its login gives the agent a readable credential (plan 21b-3 §1)",
        ));
    }
    args.extend(open.launch_args.iter().cloned());
    Ok(LaunchSpec {
        program,
        args,
        cwd: open.cwd.clone(),
        env: open.env.clone(),
        pass_env: vec![],
    })
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

/// The option id that answers `decision`, from the options of one permission request.
#[must_use]
pub fn option_for(options: &[Value], decision: &Decision) -> Option<String> {
    let order: &[&str] = match decision {
        Decision::Allow => &["allow_once", "allow_always"],
        Decision::AllowForSession => &["allow_always", "allow_once"],
        Decision::Deny(_) => &["reject_once", "reject_always"],
    };
    order.iter().find_map(|kind| {
        options
            .iter()
            .find(|option| option.get("kind").and_then(Value::as_str) == Some(kind))
            .and_then(|option| text(option, "optionId"))
    })
}

/// The `result` of a permission answer.
#[must_use]
pub fn permission_result(option: Option<String>) -> Value {
    match option {
        Some(id) => json!({"outcome": {"outcome": "selected", "optionId": id}}),
        None => json!({"outcome": {"outcome": "cancelled"}}),
    }
}

/// The decision the mode makes alone for a tool of ACP `kind`, or `None` to ask the person.
#[must_use]
pub fn mode_decision(mode: RuntimeMode, kind: &str) -> Option<Decision> {
    let reads = matches!(kind, "read" | "search" | "think" | "fetch");
    match mode {
        RuntimeMode::FullAccess => Some(Decision::Allow),
        RuntimeMode::AutoAcceptEdits if kind == "edit" => Some(Decision::Allow),
        RuntimeMode::Plan if !reads => Some(Decision::Deny("plan mode makes no changes".to_string())),
        _ => None,
    }
}

/// One message read.
#[derive(Debug, PartialEq)]
pub enum Message {
    /// A response to a request of ours other than the prompt.
    Response { id: u64, result: Result<Value, String> },
    /// Events, and replies the session must send at once.
    Events(Vec<HarnessEvent>, Vec<Value>),
}

/// Reads ACP messages into [`HarnessEvent`]s.
#[derive(Debug, Default)]
pub struct Parser {
    pub session_id: String,
    pub mode: RuntimeMode,
    /// The JSON-RPC id of the open `session/prompt`.
    pub prompt_id: Option<u64>,
    /// The turn number, for item refs.
    pub turn: u64,
    /// True while `session/load` replays history.
    pub loading: bool,
    /// Each waiting permission request: its JSON-RPC id and options, by request ref.
    pub waiting: BTreeMap<String, (Value, Vec<Value>)>,
    chunk: Option<(bool, String, String)>,
    items: u64,
}

impl Parser {
    /// Read one output line.
    pub fn parse(&mut self, line: &str) -> Message {
        if line.trim().is_empty() {
            return Message::Events(Vec::new(), Vec::new());
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return Message::Events(
                vec![HarnessEvent::Protocol {
                    message: "a line that is not JSON".to_string(),
                }],
                Vec::new(),
            );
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
                if self.prompt_id == Some(id) {
                    return Message::Events(self.turn_done(result), Vec::new());
                }
                Message::Response { id, result }
            }
            (Some(id), Some(method)) => self.agent_request(id, method, params),
            (None, Some("session/update")) => Message::Events(self.update(params), Vec::new()),
            _ => Message::Events(Vec::new(), Vec::new()),
        }
    }

    fn next_ref(&mut self, kind: char) -> String {
        self.items += 1;
        format!("{}-{}-{kind}{}", self.session_id, self.turn, self.items)
    }

    /// End the message or thought being streamed.
    fn flush(&mut self) -> Vec<HarnessEvent> {
        match self.chunk.take() {
            Some((true, item_ref, text)) => vec![HarnessEvent::ReasoningDone { item_ref, text }],
            Some((false, item_ref, text)) => vec![HarnessEvent::MessageDone { item_ref, text }],
            None => Vec::new(),
        }
    }

    fn turn_done(&mut self, result: Result<Value, String>) -> Vec<HarnessEvent> {
        let mut events = self.flush();
        let (reason, detail) = match result {
            Ok(result) => match result.get("stopReason").and_then(Value::as_str) {
                Some("cancelled") => (TurnEnd::Interrupted, None),
                Some("max_turn_requests") => (TurnEnd::MaxTurns, None),
                Some("refusal") => (TurnEnd::Failed, Some("the agent refused".to_string())),
                Some("max_tokens") => (TurnEnd::Completed, Some("max_tokens".to_string())),
                _ => (TurnEnd::Completed, None),
            },
            Err(err) if super::claude::is_usage_limit(&err) => (TurnEnd::UsageLimit, Some(err)),
            Err(err) => (TurnEnd::Failed, Some(err)),
        };
        self.prompt_id = None;
        self.waiting.clear();
        events.push(HarnessEvent::TurnDone { reason, detail });
        events
    }

    fn agent_request(&mut self, id: &Value, method: &str, params: &Value) -> Message {
        if method != "session/request_permission" {
            // fs/* and terminal/* are not declared: the harness must not reach files or commands this way
            let reply = json!({"jsonrpc": "2.0", "id": id, "error": {"code": NO_METHOD, "message": format!("{method} is not offered")}});
            return Message::Events(
                vec![HarnessEvent::Protocol {
                    message: format!("refused the agent request {method}"),
                }],
                vec![reply],
            );
        }
        let call = params.get("toolCall").unwrap_or(&Value::Null);
        let options = params
            .get("options")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let kind = text(call, "kind").unwrap_or_else(|| "other".to_string());
        if let Some(decision) = mode_decision(self.mode, &kind) {
            let result = permission_result(option_for(&options, &decision));
            return Message::Events(Vec::new(), vec![json!({"jsonrpc": "2.0", "id": id, "result": result})]);
        }
        let request_ref = text(call, "toolCallId").unwrap_or_else(|| id.to_string());
        self.waiting.insert(request_ref.clone(), (id.clone(), options));
        let tool = text(call, "title").unwrap_or(kind);
        Message::Events(
            vec![HarnessEvent::Approval {
                request_ref,
                tool,
                input: call.clone(),
            }],
            Vec::new(),
        )
    }

    fn update(&mut self, params: &Value) -> Vec<HarnessEvent> {
        if self.loading || text(params, "sessionId").as_deref() != Some(self.session_id.as_str()) {
            return Vec::new();
        }
        let update = params.get("update").unwrap_or(&Value::Null);
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some(kind @ ("agent_message_chunk" | "agent_thought_chunk")) => {
                let thought = kind == "agent_thought_chunk";
                let Some(piece) = update.get("content").and_then(|c| text(c, "text")) else {
                    return Vec::new();
                };
                let mut events = Vec::new();
                if self.chunk.as_ref().is_some_and(|(t, _, _)| *t != thought) {
                    events.extend(self.flush());
                }
                if self.chunk.is_none() {
                    let item_ref = self.next_ref(if thought { 'r' } else { 'm' });
                    self.chunk = Some((thought, item_ref, String::new()));
                }
                if let Some((_, item_ref, buffer)) = self.chunk.as_mut() {
                    buffer.push_str(&piece);
                    if !thought {
                        events.push(HarnessEvent::MessageDelta {
                            item_ref: item_ref.clone(),
                            text: piece,
                        });
                    }
                }
                events
            }
            Some("tool_call") => {
                let mut events = self.flush();
                let item_ref = text(update, "toolCallId").unwrap_or_default();
                let name = text(update, "kind")
                    .or_else(|| text(update, "title"))
                    .unwrap_or_else(|| "tool".into());
                let input = update.get("rawInput").cloned().unwrap_or_else(|| update.clone());
                events.push(HarnessEvent::ToolCall { item_ref, name, input });
                events.extend(tool_result(update));
                events
            }
            Some("tool_call_update") => tool_result(update),
            _ => Vec::new(),
        }
    }
}

fn tool_result(update: &Value) -> Vec<HarnessEvent> {
    let status = update.get("status").and_then(Value::as_str);
    if !matches!(status, Some("completed" | "failed")) {
        return Vec::new();
    }
    let output = update
        .get("rawOutput")
        .or_else(|| update.get("content"))
        .cloned()
        .unwrap_or(Value::Null);
    vec![HarnessEvent::ToolResult {
        item_ref: text(update, "toolCallId").unwrap_or_default(),
        output,
        is_error: status == Some("failed"),
    }]
}

/// An ACP session on its agent process.
pub struct AcpSession {
    process: Option<HarnessProcess>,
    parser: Parser,
    queue: VecDeque<HarnessEvent>,
    next_id: u64,
    exited: bool,
}

impl HarnessDriver for AcpDriver {
    fn kind(&self) -> DriverKind {
        DriverKind::Acp(self.0)
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            resume_after_restart: true,
            active_steering: false,
            text_deltas: true,
            approvals: true,
            interrupt: true,
            rollback: false,
            fork: false,
            plan_mode: true,
        }
    }

    fn open_session(&self, open: OpenSession, host: &ProcessHost) -> Result<Box<dyn SessionRuntime>, DriverError> {
        let spec = launch_spec(self.0, &open)?;
        let process = host.spawn(&spec, &open.session_id)?;
        let mut session = AcpSession {
            process: Some(process),
            parser: Parser {
                mode: open.mode,
                ..Parser::default()
            },
            queue: VecDeque::new(),
            next_id: 1,
            exited: false,
        };
        let init = session.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
                "clientInfo": {"name": "moqui-agent-code", "version": env!("CARGO_PKG_VERSION")},
            }),
        )?;
        let can_load = init
            .get("agentCapabilities")
            .and_then(|caps| caps.get("loadSession"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cwd = open.cwd.clone();
        let result = match &open.resume {
            Some(id) if can_load => {
                session.parser.session_id.clone_from(id);
                session.parser.loading = true;
                let loaded = session.request("session/load", json!({"sessionId": id, "cwd": cwd, "mcpServers": []}));
                session.parser.loading = false;
                loaded?;
                Value::Null
            }
            Some(_) => return Err(DriverError::Unsupported("resume: the agent cannot load a session")),
            None => {
                let created = session.request("session/new", json!({"cwd": cwd, "mcpServers": []}));
                let created = created.map_err(|err| match err {
                    DriverError::Protocol(text) if text.to_ascii_lowercase().contains("auth") => DriverError::Protocol(
                        format!("{text}: the agent needs its own login, so this flavor is unavailable (D77)"),
                    ),
                    other => other,
                })?;
                session.parser.session_id = text(&created, "sessionId")
                    .ok_or_else(|| DriverError::Protocol("session/new names no session".to_string()))?;
                created
            }
        };
        session.configure(&result, &open)?;
        let native_ref = session.parser.session_id.clone();
        session.queue.push_back(HarnessEvent::ThreadState { native_ref });
        Ok(Box::new(session))
    }
}

impl AcpSession {
    fn send(&mut self, message: &Value) -> Result<(), DriverError> {
        let process = self
            .process
            .as_mut()
            .ok_or(DriverError::Io("the session is stopped".to_string()))?;
        process.send_line(&message.to_string()).map_err(DriverError::from)
    }

    /// Pick plan mode and the model when the agent offers them.
    fn configure(&mut self, created: &Value, open: &OpenSession) -> Result<(), DriverError> {
        let offered = |list: &str, items: &str, key: &str, want: &str| {
            created
                .get(list)
                .and_then(|l| l.get(items))
                .and_then(Value::as_array)
                .is_some_and(|all| {
                    all.iter()
                        .any(|item| item.get(key).and_then(Value::as_str) == Some(want))
                })
        };
        let session = self.parser.session_id.clone();
        if open.mode == RuntimeMode::Plan && offered("modes", "availableModes", "id", "plan") {
            self.request("session/set_mode", json!({"sessionId": session, "modeId": "plan"}))?;
        }
        if let Some(model) = open.chosen_model() {
            if offered("models", "availableModels", "modelId", model) {
                self.request("session/set_model", json!({"sessionId": session, "modelId": model}))?;
            }
        }
        Ok(())
    }

    fn handle(&mut self, message: Message) -> Option<(u64, Result<Value, String>)> {
        match message {
            Message::Response { id, result } => Some((id, result)),
            Message::Events(events, replies) => {
                for reply in replies {
                    if let Err(err) = self.send(&reply) {
                        self.queue.push_back(HarnessEvent::Protocol {
                            message: err.to_string(),
                        });
                    }
                }
                self.queue.extend(events);
                None
            }
        }
    }

    /// Send a request and wait for its response; events read on the way go to the queue.
    fn request(&mut self, method: &str, params: Value) -> Result<Value, DriverError> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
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
                Recv::Line(Line::Text(line)) => {
                    let message = self.parser.parse(&line);
                    if let Some((got, result)) = self.handle(message) {
                        if got == id {
                            return result.map_err(|err| DriverError::Protocol(format!("{method}: {err}")));
                        }
                    }
                }
                Recv::Line(Line::TooLong) | Recv::Timeout => {}
                Recv::Closed => return Err(DriverError::Io(format!("the agent ended before it answered {method}"))),
            }
        }
    }
}

impl SessionRuntime for AcpSession {
    fn start_turn(&mut self, message: &str) -> Result<(), DriverError> {
        if self.parser.prompt_id.is_some() {
            return Err(DriverError::TurnActive);
        }
        let id = self.next_id;
        self.next_id += 1;
        self.parser.turn += 1;
        self.parser.prompt_id = Some(id);
        let prompt = json!({"jsonrpc": "2.0", "id": id, "method": "session/prompt",
            "params": {"sessionId": self.parser.session_id, "prompt": [{"type": "text", "text": message}]}});
        self.send(&prompt).inspect_err(|_| self.parser.prompt_id = None)
    }

    fn steer_turn(&mut self, _text: &str) -> Result<(), DriverError> {
        Err(DriverError::Unsupported(
            "steering: an ACP turn takes no input; the message waits for the next turn",
        ))
    }

    fn interrupt_turn(&mut self) -> Result<(), DriverError> {
        if self.parser.prompt_id.is_none() {
            return Err(DriverError::NoTurn);
        }
        // ACP: the client answers every waiting permission request with cancelled
        let waiting: Vec<Value> = std::mem::take(&mut self.parser.waiting)
            .into_values()
            .map(|(id, _)| id)
            .collect();
        for id in waiting {
            self.send(&json!({"jsonrpc": "2.0", "id": id, "result": permission_result(None)}))?;
        }
        let session = self.parser.session_id.clone();
        self.send(&json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": session}}))
    }

    fn respond(&mut self, request_ref: &str, decision: &Decision) -> Result<(), DriverError> {
        let (id, options) = self
            .parser
            .waiting
            .remove(request_ref)
            .ok_or_else(|| DriverError::UnknownRequest(request_ref.to_string()))?;
        let result = permission_result(option_for(&options, decision));
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}))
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
                    let message = self.parser.parse(&line);
                    self.handle(message);
                }
                Recv::Line(Line::TooLong) => self.queue.push_back(HarnessEvent::Protocol {
                    message: "a line over the size limit was dropped".to_string(),
                }),
                Recv::Timeout => return None,
                Recv::Closed => {
                    self.exited = true;
                    if self.parser.prompt_id.take().is_some() {
                        self.queue.push_back(HarnessEvent::TurnDone {
                            reason: TurnEnd::Failed,
                            detail: Some("the agent ended during the turn".to_string()),
                        });
                    }
                    let code = self
                        .process
                        .take()
                        .and_then(HarnessProcess::stop)
                        .and_then(|status| status.code());
                    self.queue.push_back(HarnessEvent::Exited { code });
                }
            }
        }
    }

    fn native_thread_ref(&self) -> Option<&str> {
        Some(&self.parser.session_id)
    }

    fn turn_active(&self) -> bool {
        self.parser.prompt_id.is_some()
    }

    fn stop(mut self: Box<Self>) {
        if let Some(process) = self.process.take() {
            process.stop();
        }
    }
}

#[cfg(all(test, unix))]
#[path = "acp_tests.rs"]
mod tests;
