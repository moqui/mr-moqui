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
//! where nothing is changed until the user approves a plan, and **Auto-approve**, where a classifier approves, asks or
//! denies each write ([`super::auto`]).
//!
//! The user chooses the mode of a conversation (`AgentConversation.runtimeModeEnumId` and `interactionModeEnumId`, the
//! fields Agent Code uses too), among those its agent has (`AgentDefinition.modes`). A run keeps the mode it started
//! with, but works in the conversation's as it is at each step ([`of_run`]), so a change applies from the next one. A
//! worker's run is never wider than the run that called it.
//!
//! Auto-approve works only where a person can be asked and only while it is allowed: `llm-facade/auto-approve@enabled` is
//! true, the agent's `modes` still has it, and the row's own surface is the drawer's or the terminal client's. A surface
//! this module does not know (an Agent Code thread's) is not one of them, whatever it is read as elsewhere. Anything
//! else that is stored as Auto works in Manual.
//!
//! In Plan every write is refused when the call is made, with the code `plan_mode` and what to do instead, whatever the
//! agent was told: a tool classed as a write before it runs ([`before`]), what a tool asks to have approved in
//! [`super::request`] ([`check`]), and the few writes that ask for no approval by their tools ([`refuse`]: `remember` and
//! `save_skill` when the user plainly asked, the terminal's typing once approved, a presentation). The exceptions are
//! named ([`PlanAllows`]). What the user does is never refused: approving a card that waited when Plan was turned on, and
//! a button of a canvas, which makes its own approval.

use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::ApprovalRequest;
use crate::prompt::Surface;
use crate::run::context::TurnContext;
use crate::run::{AgentDef, RunRow, CONVERSATION, RUN};
use crate::text_of;
use crate::tools::format::ToolError;
use crate::tools::{caps, AgentTool, ToolOutcome};
use moqui_core::context::ExecutionContext;
use moqui_core::entity::{EntityFacade, EntityValue};

/// The mode of a conversation or a run, the narrowest first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mode {
    /// Reads run, and nothing is changed: the agent ends with a plan for the user to approve.
    Plan,
    /// Reads run, and each write asks.
    #[default]
    Manual,
    /// Reads run, and a classifier approves, asks or denies each write ([`super::auto`]).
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

    /// The mode a conversation's or a run's row has stored; Manual when it has none, and for Auto on a surface that has
    /// no one at it. What it works in is [`shown`] and [`of_run`], which also ask whether Auto is allowed now.
    pub fn of(row: &EntityValue) -> Self {
        if text_of(row, "interactionModeEnumId").as_deref() == Some("AgimPlan") {
            return Mode::Plan;
        }
        match text_of(row, "runtimeModeEnumId").as_deref() {
            Some("AgrmAuto") if attended(row) => Mode::Auto,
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

/// Whether the row's stored surface is exactly the drawer's or the terminal client's. Read from the row: an unknown one
/// is read as the drawer's elsewhere ([`RunRow::of`]).
pub(super) fn attended(row: &EntityValue) -> bool {
    let surface = text_of(row, "surfaceEnumId");
    [Surface::Drawer, Surface::Tui]
        .iter()
        .any(|known| surface.as_deref() == Some(known.enum_id()))
}

/// Whether this server has Auto-approve on (`llm-facade/auto-approve@enabled`).
pub fn auto_enabled() -> bool {
    ExecutionContext::with_current(|ec| crate::facade(ec.factory()).conf().auto_approve.enabled).unwrap_or(false)
}

/// The modes a user may choose for `agent`: those its definition names that this server accepts, Manual first; none when
/// it names no other (the agent is Manual only, and a client shows no chip).
pub fn offered(agent: &AgentDef) -> Vec<Mode> {
    offered_with(agent, auto_enabled())
}

fn offered_with(agent: &AgentDef, auto: bool) -> Vec<Mode> {
    let modes: Vec<Mode> = Mode::ALL
        .into_iter()
        .filter(|mode| *mode != Mode::Auto || auto)
        .filter(|mode| *mode == Mode::Manual || agent.modes.contains(mode))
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
    let auto = auto_enabled();
    if mode == Mode::Auto && !auto {
        return Err(
            "Auto-approve is off on this server (llm-facade/auto-approve@enabled); choose manual or plan".to_string(),
        );
    }
    if mode == Mode::Manual || offered_with(agent, auto).contains(&mode) {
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

/// `stored` as it is now for the agent `agent_id`: Auto only while the server has it on and the agent still has it.
fn allowed(facade: &EntityFacade, stored: Mode, agent_id: &str) -> Result<Mode, Error> {
    if stored != Mode::Auto {
        return Ok(stored);
    }
    let has =
        auto_enabled() && AgentDef::load(facade, agent_id)?.is_some_and(|agent| agent.modes.contains(&Mode::Auto));
    Ok(if has { Mode::Auto } else { Mode::Manual })
}

/// The mode a conversation's row works in now, which is the one a client shows.
///
/// # Errors
///
/// Returns an error when its agent cannot be read.
pub(crate) fn shown(facade: &EntityFacade, row: &EntityValue) -> Result<Mode, Error> {
    allowed(facade, Mode::of(row), &text_of(row, "agentId").unwrap_or_default())
}

fn of_conversation(facade: &EntityFacade, conversation_id: &str) -> Result<Option<Mode>, Error> {
    facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .disable_authz()
        .one()?
        .map(|row| shown(facade, &row))
        .transpose()
}

/// What is wrong when a client that shows `told` sends to the conversation of `row`: its mode is another now, so a tab
/// that did not hear of it never works in a mode its user does not see.
///
/// # Errors
///
/// Returns an error when the conversation's agent cannot be read.
pub(crate) fn stale(facade: &EntityFacade, row: &EntityValue, told: Option<Mode>) -> Result<Option<String>, Error> {
    let now = shown(facade, row)?;
    let same = match told {
        Some(told) => told == now,
        // a client that says nothing of modes shows none, which is right for all but Auto
        None => now != Mode::Auto,
    };
    Ok((!same).then(|| {
        format!(
            "this conversation is in {} mode now, which this page did not show, so the message was not sent; look at the \
             mode and send it again",
            now.as_str()
        )
    }))
}

/// The mode `run` works in now: its conversation's, and for a worker's run no wider than that of the run that called
/// it, now and when it started it. A conversation that is gone leaves the mode the run started with.
///
/// # Errors
///
/// Returns an error when a row cannot be read: the step does not go on in a mode it does not know.
pub(crate) fn of_run(facade: &EntityFacade, run: &RunRow) -> Result<Mode, Error> {
    let own = allowed(facade, run.mode, &run.agent_id)?;
    let mut mode = of_conversation(facade, &run.conversation_id)?.unwrap_or(own);
    let mut parent = run.parent_run_id.clone();
    for _ in 0..MAX_PARENTS {
        let Some(parent_id) = parent.take() else {
            break;
        };
        let Some(manager) = crate::run::load_run(facade, &parent_id)? else {
            return Ok(mode.min(own));
        };
        let managers = allowed(facade, manager.mode, &manager.agent_id)?;
        mode = mode.min(of_conversation(facade, &manager.conversation_id)?.unwrap_or(managers));
        parent = manager.parent_run_id;
    }
    Ok(mode)
}

/// The mode the run of `ctx` works in as it is in the database now, which the user or a stop may have changed since its
/// round of calls began. One that cannot be read is Manual, where each write asks.
pub(crate) fn now(ctx: &TurnContext<'_>) -> Mode {
    let (Some(run), Some((_, facade))) = (ctx.run, super::factory_and_facade()) else {
        return Mode::Manual;
    };
    crate::run::quietly(|| -> Result<Mode, Error> {
        match crate::run::load_run(&facade, &run.run_id)? {
            Some(run) => of_run(&facade, &run),
            None => Ok(Mode::Manual),
        }
    })
    .unwrap_or_else(|error| {
        tracing::error!(
            "the mode of agent run {} could not be read, so it asks: {error}",
            run.run_id
        );
        Mode::Manual
    })
}

/// What an agent may ask approval for in Plan; everything else is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanAllows {
    /// The first read of a terminal session in a run, which covers reading it alone.
    TerminalRead,
    /// A Markdown file of a plan folder (`propose_edit` checks the place) that Plan did not write in this conversation.
    PlanFile,
    /// One that is new, or as Plan wrote it in this conversation: approved at once, with the decision channel `mode`.
    OwnPlanFile,
    /// The plan itself (`present_plan`).
    Plan,
}

/// Whether the call being made is made in Plan.
pub fn planning(ctx: &TurnContext<'_>) -> bool {
    ctx.approvals.run_mode == Mode::Plan
}

/// Whether the call being made is made in Auto-approve, where each act is judged by itself.
pub fn judging(ctx: &TurnContext<'_>) -> bool {
    ctx.approvals.run_mode == Mode::Auto
}

/// What the model reads of a write refused in Plan.
pub fn refusal(ctx: &TurnContext<'_>) -> ToolError {
    let instead = if ctx.caps.has(caps::PLAN) {
        "put this change in the plan as a step and end with present_plan"
    } else {
        "put this change in your answer as a step for the plan"
    };
    ToolError::new(
        "plan_mode",
        format!(
            "Plan mode is on, so this call of {} changed nothing. Go on looking, then {instead}. Do not work around it: \
             only the user can end Plan.",
            ctx.call.name
        ),
    )
}

/// The refusal of a write that asks for no approval of its own: when the call is made in Plan, and in every mode a local
/// worker's under a manager elsewhere ([`crate::run::wall`]).
pub fn refuse(ctx: &TurnContext<'_>) -> Option<ToolOutcome> {
    if planning(ctx) {
        return Some(refusal(ctx).outcome());
    }
    crate::run::wall::refuse_write(ctx).map(|refused| refused.outcome())
}

/// [`super::request`]'s check: why a write may not be asked for in Plan. The call then answers `plan_mode` however its
/// tool words a refusal ([`settle`]). Nor may a local worker under a manager elsewhere ask for one
/// ([`crate::run::wall`]), but for reading a terminal.
pub(super) fn check(ctx: &mut TurnContext<'_>, request: &ApprovalRequest) -> Option<String> {
    if request.plan_allows != Some(PlanAllows::TerminalRead) {
        if let Some(refused) = crate::run::wall::refuse_write(ctx) {
            return Some(refused.to_text());
        }
    }
    if !planning(ctx) || request.plan_allows.is_some() || request.outside_read {
        return None;
    }
    ctx.approvals.plan_refused = true;
    Some(refusal(ctx).to_text())
}

/// Whether `request` is approved by Plan itself, with no card.
pub(super) fn approves(ctx: &TurnContext<'_>, request: &ApprovalRequest) -> bool {
    planning(ctx) && request.plan_allows == Some(PlanAllows::OwnPlanFile)
}

/// The plan files of this conversation, each `{file, hash}`: those of the change sets made in Plan (an entry for each
/// time), and those its plans are kept in. `hash` is that of what Plan wrote by itself, the one thing it may write again
/// or delete with no card; it is null for a file the user approved a change of, which stays theirs, and for a plan's that
/// someone else changed. Empty with no run, and when the
/// rows cannot be read.
#[must_use]
pub fn files_written(ctx: &TurnContext<'_>) -> Vec<Json> {
    let (Some(run), Some((_, facade))) = (ctx.run, super::factory_and_facade()) else {
        return Vec::new();
    };
    let read = || -> Result<Vec<Json>, Error> {
        let runs: Vec<Value> = facade
            .find(RUN)?
            .eq("conversationId", Value::string(&run.conversation_id))
            .disable_authz()
            .list()?
            .values()
            .iter()
            .filter_map(|row| text_of(row, "agentRunId"))
            .map(Value::string)
            .collect();
        let mut files: Vec<Json> = facade
            .find(super::APPROVAL)?
            .condition(moqui_db::sql::Condition::is_in("agentRunId", runs))
            .eq("targetKind", Value::string(super::TargetKind::File.as_str()))
            .eq("statusId", Value::string(super::ApprovalStatus::Executed.status_id()))
            .order_by("requestedDate", false)
            .disable_authz()
            .list()?
            .values()
            .iter()
            .filter_map(|row| {
                let result: Json = serde_json::from_str(&text_of(row, "resultJson")?).ok()?;
                let own = text_of(row, "decisionChannel").as_deref() == Some(super::Channel::Mode.as_str());
                Some((own, result)).filter(|(own, result)| *own || result["plan"] == true)
            })
            .flat_map(|(own, result)| {
                let written = result["written"].as_array().cloned().unwrap_or_default();
                written.into_iter().map(move |entry| {
                    let hash = if own { entry["hash"].clone() } else { Json::Null };
                    json!({"file": entry["file"], "hash": hash})
                })
            })
            .collect();
        files.extend(crate::tools::plan::files_of(&facade, &run.conversation_id)?);
        Ok(files)
    };
    crate::run::quietly(read).unwrap_or_else(|error| {
        tracing::error!(
            "the plan files of agent conversation {} could not be read: {error}",
            run.conversation_id
        );
        Vec::new()
    })
}

/// The file of `written` ([`files_written`]) that `name` names: as it is answered, or by its file name alone, the last
/// written of those.
#[must_use]
pub fn file_named(written: &[Json], name: &str) -> Option<String> {
    let files = || written.iter().rev().filter_map(|entry| entry["file"].as_str());
    files()
        .find(|file| *file == name)
        .or_else(|| files().find(|file| file.rsplit('/').next() == Some(name)))
        .map(str::to_string)
}

/// The refusal of a new call of a tool classed as a write, before it runs: one added later is refused with no thought
/// of Plan. A tool that writes what Plan allows says so ([`AgentTool::plans`]) and is checked when it asks.
pub(crate) fn before(ctx: &TurnContext<'_>, tool: &dyn AgentTool) -> Option<ToolOutcome> {
    if tool.spec().classification.is_read() || tool.plans() {
        return None;
    }
    refuse(ctx)
}

/// What a call came to, in Plan's own words when [`super::request`] refused its write for Plan, and not as the user's
/// doing when Auto-approve let it through.
pub(crate) fn settle(ctx: &mut TurnContext<'_>, outcome: ToolOutcome) -> ToolOutcome {
    if std::mem::take(&mut ctx.approvals.plan_refused) && !matches!(outcome, ToolOutcome::Pause(_)) {
        return refusal(ctx).outcome();
    }
    if !std::mem::take(&mut ctx.approvals.by_auto) {
        return outcome;
    }
    let told = |text: &str| match text.strip_prefix("The user approved") {
        Some(rest) => format!("Auto-approve let through{rest}"),
        None => text.to_string(),
    };
    match outcome {
        ToolOutcome::Done(mut result) => {
            result.text = told(&result.text);
            ToolOutcome::Done(result)
        }
        ToolOutcome::Failed(text) => ToolOutcome::Failed(told(&text)),
        pause => pause,
    }
}

#[cfg(test)]
#[path = "mode_tests.rs"]
mod tests;
