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

//! Replay of a T3 provider transcript (plans 11-PoC section 5.5): the transcript plays the harness process behind a
//! [`ProcessHost::with_launcher`](crate::host::ProcessHost::with_launcher) host, so the real drivers, supervisor and
//! mirror run on T3's recorded provider frames.
//!
//! | Entry | Replay |
//! |---|---|
//! | `emit_inbound` | The frame is one stdout line. A Codex response gets the id of the request the driver sent |
//! | `expect_outbound` | The replay waits for the driver's line and checks it (below). A miss is a difference |
//! | `runtime_exit` | The replay waits for stdin to close, then the process exits. The next launch plays the next part |
//!
//! Codex frames are checked by method (a request, a notification) or by id and decision (the answer to a server
//! request); a `thread/revert` also by its `beforeTurnId`. Claude transcripts record the Agent SDK boundary, so they go through the frame map of section 5.3:
//!
//! | SDK frame | CLI frame |
//! |---|---|
//! | `query.open` | the launch arguments (`--resume` when the frame resumes, `--resume-session-at` with its `resumeSessionAt`) |
//! | `prompt.offer` | a `user` line with the same text |
//! | `query.interrupt` | `control_request` `interrupt`; the replay answers success |
//! | `permission.request` (inbound) | `control_request` `can_use_tool` |
//! | `permission.response` | the `control_response` to it, with the same behavior |

use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader};
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
#[cfg(windows)]
use std::os::windows::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::host::{HostError, LaunchSpec, Launcher, Line, Pipes};

/// The T3 transcript of `scenario` for `protocol`.
#[must_use]
pub fn fixture(scenario: &str, protocol: Protocol) -> std::path::PathBuf {
    let file = match protocol {
        Protocol::Codex => "codex_transcript.ndjson",
        Protocol::Claude => "claude_transcript.ndjson",
    };
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/t3")
        .join(scenario)
        .join(file)
}

/// How long the replay waits for an expected outbound line before it records it as missing.
pub const OUTBOUND_WAIT: Duration = Duration::from_secs(5);
/// How long a finished part waits for its stdin to close.
pub const EXIT_WAIT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Codex,
    Claude,
}

#[derive(Debug, Clone)]
enum Entry {
    Expect { label: String, frame: Value },
    Emit { frame: Value },
    Exit { ok: bool },
}

/// What the replay did so far.
#[derive(Debug, Default, Clone)]
pub struct State {
    /// The label of the outbound frame the replay waits for now, `exit` at a part's end.
    pub waiting: Option<String>,
    /// Every place the driver's frames differ from the transcript.
    pub diffs: Vec<String>,
    /// Parts started.
    pub launches: usize,
    /// Parts that reached their exit.
    pub exits: usize,
    /// The frame kind the replay holds before, until [`Replay::release`].
    pub held: Option<String>,
}

/// One transcript, played part by part.
pub struct Replay {
    pub protocol: Protocol,
    /// The transcript's `scenario`.
    pub scenario: String,
    parts: Mutex<VecDeque<Vec<Entry>>>,
    /// How many parts (runtimes) the transcript has.
    pub part_count: usize,
    /// The user texts T3 sent, in order: each turn start and steer.
    pub prompts: Vec<String>,
    /// The final assistant texts the harness sent (Codex `agentMessage` items, Claude `assistant` text blocks).
    pub replies: Vec<String>,
    state: Mutex<State>,
    changed: Condvar,
    hold: Mutex<Option<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name).and_then(Value::as_str)
}

/// The text of a user message's `content`: a string, or the text blocks of an array.
fn content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|block| text(block, "text"))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

impl Replay {
    /// Read a transcript file.
    ///
    /// # Errors
    ///
    /// The file cannot be read, a line is not JSON, or the provider is not Codex or Claude.
    pub fn load(path: &Path) -> Result<Arc<Self>, String> {
        let body = std::fs::read_to_string(path).map_err(|err| format!("{}: {err}", path.display()))?;
        Self::parse(&body)
    }

    /// Read a transcript.
    ///
    /// # Errors
    ///
    /// A line is not JSON, or the provider is not Codex or Claude.
    pub fn parse(body: &str) -> Result<Arc<Self>, String> {
        let mut protocol = None;
        let mut scenario = String::new();
        let mut parts = VecDeque::new();
        let mut part = Vec::new();
        let mut prompts = Vec::new();
        let mut replies = Vec::new();
        for (index, line) in body.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let entry: Value = serde_json::from_str(line).map_err(|err| format!("line {}: {err}", index + 1))?;
            match text(&entry, "type") {
                Some("transcript_start") => {
                    protocol = match text(&entry, "provider") {
                        Some("codex") => Some(Protocol::Codex),
                        Some("claudeAgent") => Some(Protocol::Claude),
                        other => return Err(format!("provider {other:?} is not replayed")),
                    };
                    scenario = text(&entry, "scenario").unwrap_or_default().to_string();
                }
                Some("expect_outbound") => {
                    if let Some(prompt) = prompt(entry.get("frame").unwrap_or(&Value::Null)) {
                        prompts.push(prompt);
                    }
                    part.push(Entry::Expect {
                        label: text(&entry, "label").unwrap_or_default().to_string(),
                        frame: entry.get("frame").cloned().unwrap_or(Value::Null),
                    });
                }
                Some("emit_inbound") => {
                    replies.extend(reply(entry.get("frame").unwrap_or(&Value::Null)));
                    part.push(Entry::Emit {
                        frame: entry.get("frame").cloned().unwrap_or(Value::Null),
                    });
                }
                Some("runtime_exit") => {
                    part.push(Entry::Exit {
                        ok: text(&entry, "status") == Some("success"),
                    });
                    parts.push_back(std::mem::take(&mut part));
                }
                _ => {}
            }
        }
        if !part.is_empty() {
            parts.push_back(part);
        }
        let protocol = protocol.ok_or("the transcript has no transcript_start")?;
        Ok(Arc::new(Self {
            protocol,
            scenario,
            part_count: parts.len(),
            prompts,
            replies,
            parts: Mutex::new(parts),
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
            hold: Mutex::new(None),
        }))
    }

    /// A copy of the state.
    #[must_use]
    pub fn state(&self) -> State {
        lock(&self.state).clone()
    }

    /// Block until `check` holds or `timeout` passed; whether it held. Woken by each replay step.
    pub fn wait_until(&self, timeout: Duration, mut check: impl FnMut(&State) -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.state);
        loop {
            if check(&state) {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .map_or_else(|err| err.into_inner().0, |(state, _)| state);
        }
    }

    /// Stop before the next inbound frame of `kind` (a Codex method or a Claude `type`), until [`Self::release`].
    /// A test uses it to act while a turn is still running.
    pub fn hold_before(&self, kind: &str) {
        *lock(&self.hold) = Some(kind.to_string());
    }

    /// Go on after a hold.
    pub fn release(&self) {
        self.update(|state| state.held = None);
    }

    fn wait_hold(&self, frame: &Value) {
        let kind = text(frame, "method")
            .or_else(|| text(frame, "type"))
            .unwrap_or_default();
        {
            let mut hold = lock(&self.hold);
            if hold.as_deref() != Some(kind) {
                return;
            }
            *hold = None;
        }
        self.update(|state| state.held = Some(kind.to_string()));
        if !self.wait_until(EXIT_WAIT, |state| state.held.is_none()) {
            self.diff(format!("the hold before {kind} was not released"));
            self.release();
        }
    }

    fn update(&self, change: impl FnOnce(&mut State)) {
        change(&mut lock(&self.state));
        self.changed.notify_all();
    }

    fn diff(&self, text: String) {
        self.update(|state| state.diffs.push(text));
    }

    /// The launcher that plays the next part at each spawn.
    #[must_use]
    pub fn launcher(self: &Arc<Self>) -> Launcher {
        let replay = Arc::clone(self);
        Arc::new(move |spec: &LaunchSpec| replay.launch(spec))
    }

    fn launch(self: &Arc<Self>, spec: &LaunchSpec) -> Result<Pipes, HostError> {
        let part = lock(&self.parts)
            .pop_front()
            .ok_or_else(|| HostError::Spawn("the transcript has no more runtimes".to_string()))?;
        if self.protocol == Protocol::Claude {
            self.check_open(&part, spec);
        }
        let (reader, writer) = std::io::pipe().map_err(|err| HostError::Spawn(err.to_string()))?;
        let (input_send, input) = mpsc::channel();
        // limit: host.spawn (the fixture launcher runs inside ProcessHost::spawn, which counts the session)
        std::thread::spawn(move || {
            for line in BufReader::new(reader).lines() {
                let Ok(line) = line else { return };
                if input_send.send(line).is_err() {
                    return;
                }
            }
        });
        let (out, lines) = mpsc::channel();
        let (exit, exited) = mpsc::channel();
        self.update(|state| state.launches += 1);
        let replay = Arc::clone(self);
        // limit: host.spawn
        std::thread::spawn(move || replay.play(part, &input, &out, &exit));
        Ok(Pipes {
            stdin: Box::new(writer),
            lines,
            exited,
        })
    }

    /// `query.open` maps to the launch: a resuming open needs `--resume`.
    fn check_open(&self, part: &[Entry], spec: &LaunchSpec) {
        let Some(Entry::Expect { frame, .. }) = part.first() else {
            return;
        };
        if text(frame, "type") != Some("query.open") {
            return;
        }
        let options = frame.get("options").cloned().unwrap_or(Value::Null);
        let resumes = options.get("resume").is_some_and(Value::is_string);
        let has_resume = spec.args.iter().any(|arg| arg == "--resume");
        if resumes != has_resume {
            self.diff(format!("query.open: resume {resumes}, launch args {:?}", spec.args));
        }
        let want_at = options.get("resumeSessionAt").and_then(Value::as_str);
        let got_at = spec
            .args
            .iter()
            .position(|arg| arg == "--resume-session-at")
            .and_then(|at| spec.args.get(at + 1))
            .map(String::as_str);
        if want_at != got_at {
            self.diff(format!(
                "query.open: resumeSessionAt {want_at:?}, launch args {:?}",
                spec.args
            ));
        }
    }

    fn play(&self, part: Vec<Entry>, input: &Receiver<String>, out: &Sender<Line>, exit: &Sender<ExitStatus>) {
        let mut ids = BTreeMap::new();
        let mut requests = 0usize;
        let mut echoes = Echoes::default();
        for entry in part {
            match entry {
                Entry::Emit { frame } => {
                    self.wait_hold(&frame);
                    let frame = match self.protocol {
                        Protocol::Codex => codex_inbound(frame, &ids),
                        Protocol::Claude => claude_inbound(frame, &mut requests),
                    };
                    let ended = text(&frame, "type") == Some("result");
                    if out.send(Line::Text(frame.to_string())).is_err() {
                        return;
                    }
                    if self.protocol == Protocol::Claude && ended {
                        echoes.turn_ended(out);
                    }
                }
                Entry::Expect { label, frame } => {
                    self.update(|state| state.waiting = Some(label.clone()));
                    match self.protocol {
                        Protocol::Codex => self.expect_codex(&label, &frame, input, out, &mut ids),
                        Protocol::Claude => self.expect_claude(&label, &frame, input, out, &mut echoes),
                    }
                    self.update(|state| state.waiting = None);
                }
                Entry::Exit { ok } => {
                    self.update(|state| state.waiting = Some("exit".to_string()));
                    let deadline = Instant::now() + EXIT_WAIT;
                    loop {
                        match input.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                            Ok(line) => self.diff(format!("after the runtime exit: {line}")),
                            Err(RecvTimeoutError::Disconnected) => break,
                            Err(RecvTimeoutError::Timeout) => {
                                self.diff("stdin stayed open after the runtime exit".to_string());
                                break;
                            }
                        }
                    }
                    #[cfg(unix)]
                    let raw_exit = if ok { 0 } else { 1 << 8 };
                    #[cfg(windows)]
                    let raw_exit = u32::from(!ok);
                    let _ = exit.send(ExitStatus::from_raw(raw_exit));
                    self.update(|state| {
                        state.waiting = None;
                        state.exits += 1;
                    });
                    return;
                }
            }
        }
    }

    fn next_line(&self, label: &str, input: &Receiver<String>) -> Option<Value> {
        loop {
            match input.recv_timeout(OUTBOUND_WAIT) {
                Ok(line) => match serde_json::from_str::<Value>(&line) {
                    Ok(value) => return Some(value),
                    Err(_) => self.diff(format!("{label}: the driver sent a line that is not JSON: {line}")),
                },
                Err(_) => {
                    self.diff(format!("{label}: the driver did not send it"));
                    return None;
                }
            }
        }
    }

    fn expect_codex(
        &self,
        label: &str,
        expected: &Value,
        input: &Receiver<String>,
        out: &Sender<Line>,
        ids: &mut BTreeMap<i64, Value>,
    ) {
        while let Some(line) = self.next_line(label, input) {
            match text(expected, "method") {
                Some(method) => {
                    if text(&line, "method") == Some(method) {
                        if method == "thread/revert" {
                            let want = expected.pointer("/params/beforeTurnId");
                            let got = line.pointer("/params/beforeTurnId");
                            if want != got {
                                self.diff(format!("{label}: beforeTurnId {got:?}, T3 sent {want:?}"));
                            }
                        }
                        if let (Some(want), Some(got)) = (expected.get("id").and_then(Value::as_i64), line.get("id")) {
                            ids.insert(want, got.clone());
                        }
                        return;
                    }
                    self.diff(format!("{label}: the driver sent {} first", short(&line)));
                    // answer an unexpected request, so the driver does not wait on it
                    if let (Some(id), Some(_)) = (line.get("id"), line.get("method")) {
                        let _ = out.send(Line::Text(json!({"id": id, "result": {}}).to_string()));
                    }
                }
                None => {
                    // the answer to a server request: the same id and decision
                    if line.get("method").is_none() && line.get("id") == expected.get("id") {
                        let want = expected.pointer("/result/decision");
                        let got = line.pointer("/result/decision");
                        if want != got {
                            self.diff(format!("{label}: decision {got:?}, T3 sent {want:?}"));
                        }
                        return;
                    }
                    self.diff(format!("{label}: the driver sent {} first", short(&line)));
                }
            }
        }
    }

    fn expect_claude(
        &self,
        label: &str,
        expected: &Value,
        input: &Receiver<String>,
        out: &Sender<Line>,
        echoes: &mut Echoes,
    ) {
        let kind = text(expected, "type").unwrap_or_default();
        if kind == "query.open" {
            // checked against the launch arguments
            return;
        }
        while let Some(line) = self.next_line(label, input) {
            let line_type = text(&line, "type").unwrap_or_default();
            match kind {
                "prompt.offer" if line_type == "user" => {
                    let want = content_text(expected.pointer("/message/message/content"));
                    let got = content_text(line.pointer("/message/content"));
                    if want != got {
                        self.diff(format!("{label}: text {got:?}, T3 sent {want:?}"));
                    }
                    let mut echo = line.clone();
                    echo["isReplay"] = json!(true);
                    echoes.offered(echo.to_string(), out);
                    return;
                }
                "query.interrupt"
                    if line_type == "control_request"
                        && line.pointer("/request/subtype") == Some(&json!("interrupt")) =>
                {
                    let id = line.get("request_id").cloned().unwrap_or(Value::Null);
                    let answer = json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": {}}});
                    let _ = out.send(Line::Text(answer.to_string()));
                    return;
                }
                "permission.response" if line_type == "control_response" => {
                    let want = expected.pointer("/result/behavior");
                    let got = line.pointer("/response/response/behavior");
                    if want != got {
                        self.diff(format!("{label}: behavior {got:?}, T3 sent {want:?}"));
                    }
                    return;
                }
                _ => self.diff(format!("{label}: the driver sent {} first", short(&line))),
            }
        }
    }
}

/// The CLI's `--replay-user-messages` echoes, which the SDK transcripts do not record. The CLI echoes a user line when it
/// takes it: at once when no query runs, else after the running query's `result` (T3's steer with `priority: "now"`
/// ends the first query, then the steer runs as its own query).
#[derive(Default)]
struct Echoes {
    busy: bool,
    waiting: std::collections::VecDeque<String>,
}

impl Echoes {
    fn offered(&mut self, echo: String, out: &Sender<Line>) {
        if self.busy {
            self.waiting.push_back(echo);
        } else {
            self.busy = true;
            let _ = out.send(Line::Text(echo));
        }
    }

    fn turn_ended(&mut self, out: &Sender<Line>) {
        self.busy = false;
        if let Some(echo) = self.waiting.pop_front() {
            self.busy = true;
            let _ = out.send(Line::Text(echo));
        }
    }
}

/// The user text of a Codex `turn/start` or `turn/steer`, or a Claude `prompt.offer`.
fn prompt(frame: &Value) -> Option<String> {
    match (text(frame, "method"), text(frame, "type")) {
        (Some("turn/start" | "turn/steer"), _) => Some(content_text(frame.pointer("/params/input"))),
        (_, Some("prompt.offer")) => Some(content_text(frame.pointer("/message/message/content"))),
        _ => None,
    }
}

/// The assistant texts of one inbound frame.
fn reply(frame: &Value) -> Vec<String> {
    if text(frame, "method") == Some("item/completed") {
        let item = frame.pointer("/params/item").unwrap_or(&Value::Null);
        if text(item, "type") == Some("agentMessage") {
            return text(item, "text").map(str::to_string).into_iter().collect();
        }
        return Vec::new();
    }
    if text(frame, "type") != Some("assistant") {
        return Vec::new();
    }
    let blocks = frame.pointer("/message/content").and_then(Value::as_array);
    blocks
        .into_iter()
        .flatten()
        .filter(|block| text(block, "type") == Some("text"))
        .filter_map(|block| text(block, "text").map(str::to_string))
        .collect()
}

fn short(line: &Value) -> String {
    let text = line.to_string();
    crate::run::mirror::cut(&text, 200).to_string()
}

/// A Codex response carries the id the driver gave its request.
fn codex_inbound(mut frame: Value, ids: &BTreeMap<i64, Value>) -> Value {
    if frame.get("method").is_none() {
        if let Some(id) = frame.get("id").and_then(Value::as_i64) {
            if let Some(actual) = ids.get(&id) {
                frame["id"] = actual.clone();
            }
        }
    }
    frame
}

/// The SDK's `permission.request` is the CLI's `can_use_tool` control request.
fn claude_inbound(frame: Value, requests: &mut usize) -> Value {
    if text(&frame, "type") != Some("permission.request") {
        return frame;
    }
    *requests += 1;
    let options = frame.get("options").cloned().unwrap_or(Value::Null);
    json!({
        "type": "control_request",
        "request_id": format!("replay-{requests}"),
        "request": {
            "subtype": "can_use_tool",
            "tool_name": frame.get("toolName"),
            "input": frame.get("input"),
            "tool_use_id": options.get("toolUseID"),
            "permission_suggestions": options.get("suggestions"),
            "blocked_path": options.get("blockedPath"),
        },
    })
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;
