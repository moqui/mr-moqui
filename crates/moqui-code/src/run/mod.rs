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

//! Harness runs (plans/agent-code/02-Orchestration.md sections 4 and 5): the run states, the [`mirror`] that writes
//! what a harness says into the run and message tables, and the [`supervisor`] that keeps the live sessions.
//!
//! Status ids: the framework's A2A run states (`AgrSubmitted`, `AgrWorking`, `AgrInputRequired`, `AgrCompleted`,
//! `AgrFailed`, `AgrCanceled`) and the states Agent Code adds in its type data (`AgrQueued`, `AgrPrepared`,
//! `AgrInterrupted`, `AgrLimited`, `AgrRolledBack`). The plan's `AgrCancelled` is the framework's `AgrCanceled`, so
//! one id means one state (DECISIONS-FOR-REVIEW.md row 14).

pub mod anchor;
pub mod batch;
pub mod chain;
// The prototype records dispatch without running a turn. Keep the native lease as the only production owner.
#[cfg(test)]
pub mod durable_bridge;
pub mod effects;
pub mod lease;
pub mod mirror;
pub mod recovery;
pub mod supervisor;

use crate::driver::TurnEnd;

pub(crate) const RUN: &str = "moqui.agent.AgentRun";
pub(crate) const MESSAGE: &str = "moqui.agent.AgentMessage";
pub(crate) const PART: &str = "moqui.agent.AgentMessagePart";
pub(crate) const TOOL_CALL: &str = "moqui.agent.AgentToolCall";
pub(crate) const APPROVAL: &str = "moqui.agent.AgentApproval";
pub(crate) const RUN_EVENT: &str = "moqui.agent.AgentRunEvent";
pub(crate) const INPUT: &str = "moqui.agent.AgentInput";
pub(crate) const SESSION: &str = "moqui.agent.code.AgentHarnessSession";
pub(crate) const HARNESS_THREAD: &str = "moqui.agent.code.AgentHarnessThread";
pub(crate) const ATTEMPT: &str = "moqui.agent.code.AgentRunAttempt";
pub(crate) const PROVIDER: &str = "moqui.agent.code.AgentProviderInstance";
pub(crate) const ACCOUNT: &str = "moqui.agent.code.AgentProviderAccount";

pub const QUEUED: &str = "AgrQueued";
pub const PREPARED: &str = "AgrPrepared";
pub const SUBMITTED: &str = "AgrSubmitted";
pub const WORKING: &str = "AgrWorking";
pub const INPUT_REQUIRED: &str = "AgrInputRequired";
pub const COMPLETED: &str = "AgrCompleted";
pub const FAILED: &str = "AgrFailed";
pub const CANCELED: &str = "AgrCanceled";
pub const INTERRUPTED: &str = "AgrInterrupted";
pub const LIMITED: &str = "AgrLimited";
pub const ROLLED_BACK: &str = "AgrRolledBack";

/// The states a run does not leave.
pub const TERMINAL: &[&str] = &[
    COMPLETED,
    FAILED,
    CANCELED,
    INTERRUPTED,
    LIMITED,
    ROLLED_BACK,
    "AgrRejected",
];

/// The states of a run that holds its thread: the next run waits in the queue.
pub const ACTIVE: &[&str] = &[SUBMITTED, WORKING, INPUT_REQUIRED];

#[must_use]
pub fn is_terminal(status: &str) -> bool {
    TERMINAL.contains(&status)
}

#[must_use]
pub fn is_active(status: &str) -> bool {
    ACTIVE.contains(&status)
}

/// The run state a turn end writes. `cancel_requested` is the run's `cancelRequested`: a turn that a user stopped
/// ends interrupted even when the harness calls it failed.
#[must_use]
pub fn end_status(reason: TurnEnd, cancel_requested: bool) -> &'static str {
    match reason {
        TurnEnd::Completed if !cancel_requested => COMPLETED,
        TurnEnd::UsageLimit => LIMITED,
        TurnEnd::Interrupted => INTERRUPTED,
        _ if cancel_requested => INTERRUPTED,
        TurnEnd::Completed => COMPLETED,
        _ => FAILED,
    }
}

/// The attempt reason enum ids (`AgentRunAttempt.reasonEnumId`).
pub const ATTEMPT_FIRST: &str = "AgraFirst";
pub const ATTEMPT_RESTART: &str = "AgraSteeringRestart";
pub const ATTEMPT_RECOVERY: &str = "AgraRecovery";

/// Tries a turn gets before a 4th is refused with `restart_loop` (section 5).
pub const MAX_ATTEMPTS: i64 = 3;

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
