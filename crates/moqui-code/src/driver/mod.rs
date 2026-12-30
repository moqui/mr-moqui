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

//! The engine seam (plans/agent-code/03-Providers.md section 2): a harness driver opens a session on a harness process,
//! starts, steers and interrupts turns, answers its approvals, and turns what the harness says into
//! [`HarnessEvent`]s, which the mirror writes (section 2.1). One module per driver: [`claude`], [`codex`], [`acp`].
//!
//! The seam is synchronous: a session runs on its own thread and reads events with a timeout, as the process host
//! reads lines. The plan's `async` trait waits for the run loop of the orchestration; this crate has no async runtime.

pub mod acp;
pub mod claude;
pub mod codex;
#[cfg(test)]
pub(crate) mod replay;

use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;

use crate::host::{HostError, ProcessHost};

/// A driver kind, as the `AgentHarnessDriver` enum (plans/agent-code/01-Data-Mapping.md section 12).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverKind {
    Codex,
    Claude,
    /// An Agent Client Protocol flavor.
    Acp(acp::Flavor),
}

impl DriverKind {
    /// The enum id.
    #[must_use]
    pub fn enum_id(self) -> &'static str {
        match self {
            Self::Codex => "AghdCodex",
            Self::Claude => "AghdClaude",
            Self::Acp(acp::Flavor::Grok) => "AghdGrok",
            Self::Acp(acp::Flavor::Local) => "AghdAcpLocal",
            Self::Acp(acp::Flavor::Registry) => "AghdAcpRegistry",
        }
    }

    /// The default binary name.
    #[must_use]
    pub fn binary(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Acp(acp::Flavor::Grok) => "grok",
            // the instance names the command
            Self::Acp(_) => "",
        }
    }
}

/// The runtime mode of a thread (plans/agent-code/02-Orchestration.md section 4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RuntimeMode {
    /// Every tool that writes asks first.
    #[default]
    Supervised,
    /// File edits go on; other writes ask.
    AutoAcceptEdits,
    /// Nothing asks.
    FullAccess,
    /// Plan only: no writes.
    Plan,
}

/// What a driver declares it can do; the UI hides what is not declared (section 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct Capabilities {
    pub resume_after_restart: bool,
    pub active_steering: bool,
    pub text_deltas: bool,
    pub approvals: bool,
    pub interrupt: bool,
    pub rollback: bool,
    pub fork: bool,
    pub plan_mode: bool,
}

/// What a session opens with.
#[derive(Debug, Clone, Default)]
pub struct OpenSession {
    /// The harness session id: the log file name and the key of `AgentHarnessSession`.
    pub session_id: String,
    /// The binary; empty for the driver's default name on `PATH`.
    pub program: Option<PathBuf>,
    /// The work root.
    pub cwd: PathBuf,
    /// The model id; `None` or `"default"` lets the harness choose.
    pub model: Option<String>,
    pub mode: RuntimeMode,
    /// The native thread to resume (Claude's session id, Codex's thread id).
    pub resume: Option<String>,
    /// Variables for the process: the account home and the instance's env rows.
    pub env: Vec<(String, String)>,
    /// Extra launch arguments of the instance, one literal argument each.
    pub launch_args: Vec<String>,
    /// Claude only: resume `resume` at this assistant message, dropping what came after it (a rollback).
    pub resume_at: Option<String>,
}

impl OpenSession {
    /// The model, unless it is the `"default"` sentinel.
    #[must_use]
    pub fn chosen_model(&self) -> Option<&str> {
        self.model
            .as_deref()
            .filter(|model| !model.is_empty() && *model != "default")
    }
}

/// How a turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEnd {
    Completed,
    Interrupted,
    Failed,
    /// The account's usage limit; the run can continue after the reset.
    UsageLimit,
    /// The harness's own turn cap.
    MaxTurns,
}

/// A decision on an approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// Allow this and the same kind of call for the rest of the session.
    AllowForSession,
    Deny(String),
}

/// What the harness said, for the mirror (section 2.1). A delta is live only; the done events are stored, keyed by
/// `item_ref` so that a replay writes no second row.
#[derive(Debug, Clone, PartialEq)]
pub enum HarnessEvent {
    SessionState {
        state: String,
        model: Option<String>,
    },
    ThreadState {
        native_ref: String,
    },
    MessageDelta {
        item_ref: String,
        text: String,
    },
    MessageDone {
        item_ref: String,
        text: String,
    },
    ReasoningDone {
        item_ref: String,
        text: String,
    },
    ToolCall {
        item_ref: String,
        name: String,
        input: Value,
    },
    ToolResult {
        item_ref: String,
        output: Value,
        is_error: bool,
    },
    Approval {
        request_ref: String,
        tool: String,
        input: Value,
    },
    Usage {
        input_tokens: u64,
        output_tokens: u64,
        cost_usd: Option<f64>,
    },
    TurnDone {
        reason: TurnEnd,
        detail: Option<String>,
    },
    /// A line the driver could not read; the turn goes on.
    Protocol {
        message: String,
    },
    /// The process ended.
    Exited {
        code: Option<i32>,
    },
}

/// Why a driver call failed.
#[derive(Debug)]
pub enum DriverError {
    Host(HostError),
    /// The harness's stdin is closed or the write failed.
    Io(String),
    /// A turn runs already (`previous_turn_active`).
    TurnActive,
    /// No turn runs.
    NoTurn,
    /// No approval waits with that id.
    UnknownRequest(String),
    /// The harness refused or answered what the driver does not read.
    Protocol(String),
    Unsupported(&'static str),
}

impl std::fmt::Display for DriverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Host(err) => write!(f, "{err}"),
            Self::Io(text) => write!(f, "the harness did not take the input: {text}"),
            Self::TurnActive => f.write_str("previous_turn_active: a turn runs already"),
            Self::NoTurn => f.write_str("no turn runs"),
            Self::UnknownRequest(id) => write!(f, "no approval waits with id {id}"),
            Self::Protocol(text) => write!(f, "harness protocol: {text}"),
            Self::Unsupported(what) => write!(f, "this harness does not support {what}"),
        }
    }
}

impl std::error::Error for DriverError {}

impl From<HostError> for DriverError {
    fn from(err: HostError) -> Self {
        Self::Host(err)
    }
}

impl From<std::io::Error> for DriverError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

/// A harness driver.
pub trait HarnessDriver: Send + Sync {
    fn kind(&self) -> DriverKind;
    fn capabilities(&self) -> Capabilities;
    /// Start the harness process and open a session on it.
    ///
    /// # Errors
    ///
    /// When the process does not start or its handshake fails.
    fn open_session(&self, open: OpenSession, host: &ProcessHost) -> Result<Box<dyn SessionRuntime>, DriverError>;
}

/// One open session on a harness process.
pub trait SessionRuntime: Send {
    /// Send the user's message as a new turn.
    ///
    /// # Errors
    ///
    /// [`DriverError::TurnActive`] while a turn runs, or when the harness does not take it.
    fn start_turn(&mut self, text: &str) -> Result<(), DriverError>;
    /// Add the user's message to the running turn.
    ///
    /// # Errors
    ///
    /// [`DriverError::NoTurn`] with no turn, or when the harness does not take it.
    fn steer_turn(&mut self, text: &str) -> Result<(), DriverError>;
    /// Ask the harness to stop the running turn; its [`HarnessEvent::TurnDone`] follows.
    ///
    /// # Errors
    ///
    /// [`DriverError::NoTurn`] with no turn, or when the harness does not take it.
    fn interrupt_turn(&mut self) -> Result<(), DriverError>;
    /// Answer an [`HarnessEvent::Approval`].
    ///
    /// # Errors
    ///
    /// [`DriverError::UnknownRequest`] for an id that does not wait.
    fn respond(&mut self, request_ref: &str, decision: &Decision) -> Result<(), DriverError>;
    /// The next event, waiting at most `timeout`; `None` on timeout or after [`HarnessEvent::Exited`].
    fn next_event(&mut self, timeout: Duration) -> Option<HarnessEvent>;
    /// The native thread id, once the harness has named it.
    fn native_thread_ref(&self) -> Option<&str>;
    /// Whether a turn runs.
    fn turn_active(&self) -> bool;
    /// The harness's id of the running turn, when it names one (Codex does; Claude does not). The mirror stores it
    /// as `AgentRunAttempt.harnessTurnRef`, the proof that the prompt arrived.
    fn turn_ref(&self) -> Option<&str> {
        None
    }
    /// Drop the last `turns` turns from the native thread (a rollback). No turn may run.
    ///
    /// # Errors
    ///
    /// [`DriverError::TurnActive`] while a turn runs; [`DriverError::Unsupported`] when the driver cannot; a
    /// harness that refuses.
    fn rollback(&mut self, turns: usize) -> Result<(), DriverError> {
        let _ = turns;
        Err(DriverError::Unsupported("rollback"))
    }
    /// Stop the process.
    fn stop(self: Box<Self>);
}
