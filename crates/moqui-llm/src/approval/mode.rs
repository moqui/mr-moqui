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
//! How an agent works in a conversation (docs/ai/Assist.md, Modes): **Manual**, where each write asks the user, **Plan**,
//! where nothing is changed until the user approves a plan, and **Auto-approve**, which is not offered yet.
//!
//! The user chooses the mode of a conversation (`AgentConversation.runtimeModeEnumId` and `interactionModeEnumId`, the
//! fields Agent Code uses too), among those its agent has (`AgentDefinition.modes`). A run keeps the mode it started
//! with, but works in the conversation's as it is at each step ([`of_run`]), so a change applies from the next one. A
//! worker's run is never wider than the run that called it.

use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::run::{AgentDef, RunRow, CONVERSATION};
use crate::text_of;
use moqui_core::entity::{EntityFacade, EntityValue};

/// The mode of a conversation or a run, the narrowest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mode {
    /// Reads run, and nothing is changed: the agent ends with a plan for the user to approve.
    Plan,
    /// Reads run, and each write asks.
    #[default]
    Manual,
    /// Reads run, and a classifier approves, asks or denies each write (plans/Assist-Upgrades.md, D). Not accepted yet.
    Auto,
}

/// Managers of managers looked at for a run's mode: a worker calls no workers, so one is there at most.
const MAX_PARENTS: usize = 4;

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Manual, Mode::Plan, Mode::Auto];

    /// The name a client uses and `AgentDefinition.modes` lists.
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Plan => "plan",
            Mode::Manual => "manual",
            Mode::Auto => "auto",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        Self::ALL
            .into_iter()
            .find(|mode| mode.as_str().eq_ignore_ascii_case(text))
    }

    /// The `AgentRuntimeMode` and `AgentInteractionMode` ids it is stored as.
    pub fn enum_ids(self) -> (&'static str, &'static str) {
        match self {
            Mode::Plan => ("AgrmApproval", "AgimPlan"),
            Mode::Manual => ("AgrmApproval", "AgimDefault"),
            Mode::Auto => ("AgrmAuto", "AgimDefault"),
        }
    }

    /// The mode of a conversation's or a run's row; Manual when it has none.
    pub fn of(row: &EntityValue) -> Self {
        if text_of(row, "interactionModeEnumId").as_deref() == Some("AgimPlan") {
            return Mode::Plan;
        }
        match text_of(row, "runtimeModeEnumId").as_deref() {
            Some("AgrmAuto") => Mode::Auto,
            _ => Mode::Manual,
        }
    }

    /// Put it on a conversation's or a run's row.
    pub fn set_on(self, row: &mut EntityValue) {
        let (runtime, interaction) = self.enum_ids();
        row.set("runtimeModeEnumId", Value::string(runtime));
        row.set("interactionModeEnumId", Value::string(interaction));
    }
}

/// The modes a user may choose for `agent`: those its definition names that this server accepts, Manual first; none when
/// it names no other (the agent is Manual only, and a client shows no chip).
pub fn offered(agent: &AgentDef) -> Vec<Mode> {
    let modes: Vec<Mode> = Mode::ALL
        .into_iter()
        .filter(|mode| *mode != Mode::Auto && (*mode == Mode::Manual || agent.modes.contains(mode)))
        .collect();
    if modes.len() > 1 {
        modes
    } else {
        Vec::new()
    }
}

/// Whether a user may choose `mode` for `agent`.
///
/// # Errors
///
/// Why not, for the user.
pub fn choosable(agent: &AgentDef, mode: Mode) -> Result<(), String> {
    if mode == Mode::Auto {
        return Err("Auto-approve is not available on this server yet; choose manual or plan".to_string());
    }
    if mode == Mode::Manual || offered(agent).contains(&mode) {
        return Ok(());
    }
    let name = if agent.name.is_empty() {
        &agent.agent_id
    } else {
        &agent.name
    };
    Err(format!("{name} has no {} mode", mode.as_str()))
}

/// Make `mode` the conversation's, in the transaction in place.
///
/// # Errors
///
/// Returns an error when the row cannot be written.
pub(crate) fn choose(facade: &EntityFacade, conversation_id: &str, mode: Mode) -> Result<(), Error> {
    let (runtime, interaction) = mode.enum_ids();
    facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .for_update(true)
        .disable_authz()
        .update_all([
            ("runtimeModeEnumId".to_string(), Value::string(runtime)),
            ("interactionModeEnumId".to_string(), Value::string(interaction)),
        ])
        .map(|_| ())
}

fn of_conversation(facade: &EntityFacade, conversation_id: &str) -> Result<Option<Mode>, Error> {
    Ok(facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .disable_authz()
        .one()?
        .map(|row| Mode::of(&row)))
}

/// The mode `run` works in now: its conversation's, and for a worker's run no wider than that of the run that called
/// it, now and when it started it. A conversation that is gone leaves the mode the run started with.
///
/// # Errors
///
/// Returns an error when a row cannot be read: the step does not go on in a mode it does not know.
pub(crate) fn of_run(facade: &EntityFacade, run: &RunRow) -> Result<Mode, Error> {
    let mut mode = of_conversation(facade, &run.conversation_id)?.unwrap_or(run.mode);
    let mut parent = run.parent_run_id.clone();
    for _ in 0..MAX_PARENTS {
        let Some(parent_id) = parent.take() else {
            break;
        };
        let Some(manager) = crate::run::load_run(facade, &parent_id)? else {
            return Ok(mode.min(run.mode));
        };
        mode = mode.min(of_conversation(facade, &manager.conversation_id)?.unwrap_or(manager.mode));
        parent = manager.parent_run_id;
    }
    Ok(mode)
}

#[cfg(test)]
#[path = "mode_tests.rs"]
mod tests;
