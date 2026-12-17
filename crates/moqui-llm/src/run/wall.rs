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

//! What a worker that keeps to local models may let out to a manager on a model elsewhere (docs/ai/Assist.md "Workers";
//! Assist-Upgrades2 F5): nothing, until its user sends it. Keeping to local models goes down to a manager's workers
//! ([`super::model`]), and this is the way up. It holds in every mode, and no judge, policy, lesson, leave or earlier
//! answer is asked: only the user's decision on the task lets a worker's words through ([`super::tasks::decide`]).
//!
//! The ways out of such a worker, and what closes each:
//!
//! - **Its answer, its errors and the pictures it names** are on the task alone. They reach the manager's model in one
//!   place, [`super::tasks::tell`], which asks [`Standing`] of the very model the step calls.
//! - **How it stands**, between the two: fixed words ([`super::tasks::status_line`]), with no line of its tools, no count
//!   and no cost.
//! - **Its questions and approvals** go to its user and never to its manager, whatever the models are.
//! - **What it writes** could be read elsewhere by the manager: it writes nothing. Its step offers it only reads, and a
//!   write is refused before it runs and as it asks for its approval ([`refuse_write`], at the three places where Plan
//!   refuses one, [`crate::approval::mode`]).
//! - **What it calls** elsewhere could take its words along, a read too: no remote agent, MCP tool, site or host of
//!   repositories is offered to it or called ([`refuse_out`]), and a tool call of it has any other remote call refused, a
//!   service's and a screen's too ([`moqui_core::entity::fence::keep_in`]).
//! - **Its thread, its tools' results, files and artifacts** are its conversation's: the tools that read a file, a spilled
//!   result or a picture by name read their own conversation's. The services that show a conversation, a run, its events, an
//!   approval or a call to its user refuse an agent on a model elsewhere or for a client elsewhere ([`closed`]).
//!
//! A manager on a local model is told a worker's words as before. Its conversation then has them, so it is held to local
//! models from there on ([`super::model::hold_local`]), as any conversation a local run put its words in: a fallback
//! elsewhere after that would take them along. The same when such a worker writes something while its manager is local.
//!
//! What cannot be read counts as a manager elsewhere.

use std::sync::Arc;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;

use super::context::TurnContext;
use super::model::{self, Standing};
use super::{load_run, quietly, AgentDef, RunRow};
use crate::approval;
use crate::prompt::Surface;
use crate::registry::Target;
use crate::tools::format::ToolError;
use crate::tools::{AgentTool, ToolInput, ToolOutcome};

/// How a worker's run stands to its manager's model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wall {
    /// It does not keep to local models, or is no worker's: what it has goes to its manager as any text does.
    None,
    /// It keeps to local models, as its manager does by a rule: the manager never calls one elsewhere while that holds.
    /// `own` when the worker would without it.
    Kept { own: bool },
    /// It keeps to local models, and its manager is on one now by no rule.
    Near,
    /// It keeps to local models, and its manager's calls go elsewhere now.
    Shut,
}

/// The wall between the worker's run `child` and its manager as they are now.
pub(crate) fn of_run(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, child: &RunRow) -> Wall {
    read_of(factory, facade, child).unwrap_or_else(|error| {
        tracing::error!(
            "what worker run {} may tell its manager could not be read, so it waits for its user: {error}",
            child.run_id
        );
        Wall::Shut
    })
}

fn read_of(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, child: &RunRow) -> Result<Wall, Error> {
    quietly(|| {
        let standing = Standing::of(facade, child)?;
        let Some(manager) = &standing.manager else {
            return Ok(Wall::None);
        };
        let registry = crate::facade(factory).registry(facade);
        let agent = AgentDef::load(facade, &child.agent_id)?.ok_or_else(|| Error::new("the worker's agent is gone"))?;
        if !standing.keeps_local(&registry, &agent) {
            return Ok(Wall::None);
        }
        if model::run_keeps_local(&registry, facade, &manager.run.run_id) {
            let own = registry.local_only(Some(model::worker_feature(&agent)), agent.local_only);
            return Ok(Wall::Kept { own });
        }
        Ok(if at_local(factory, facade, &manager.run)? {
            Wall::Near
        } else {
            Wall::Shut
        })
    })
}

/// Whether the next call of `run` goes to a local endpoint, as far as is known outside its own step: by its model now, by
/// where it went since that did not answer, and by its last step.
fn at_local(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, run: &RunRow) -> Result<bool, Error> {
    let registry = crate::facade(factory).registry(facade);
    let agent = AgentDef::load(facade, &run.agent_id)?.ok_or_else(|| Error::new("the manager's agent is gone"))?;
    let (target, local_only) = model::of_run(&registry, facade, &agent, run)?;
    if !target.endpoint.local {
        return Ok(false);
    }
    if super::step::fallen_back(factory, &run.run_id, &target, local_only).is_some_and(|now| !now.endpoint.local) {
        return Ok(false);
    }
    // on another node the fallback is known by the step alone
    Ok(match model::last_model(facade, &run.run_id)? {
        Some((model, Some(_))) => registry
            .resolve_model(&model, target.reasoning)
            .is_ok_and(|last| last.endpoint.local),
        _ => true,
    })
}

/// The model the next call of `run` goes to, as far as is known outside its own step: the one that stands in for its own
/// where that did not answer.
///
/// # Errors
///
/// Returns an error when the rows cannot be read, or no model can take its calls.
pub(crate) fn calls_now(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    run: &RunRow,
) -> Result<String, Error> {
    let registry = crate::facade(factory).registry(facade);
    let agent = AgentDef::load(facade, &run.agent_id)?.ok_or_else(|| Error::new("the run's agent is gone"))?;
    let (target, local_only) = model::of_run(&registry, facade, &agent, run)?;
    if let Some(now) = super::step::fallen_back(factory, &run.run_id, &target, local_only) {
        return Ok(now.model.id);
    }
    Ok(match model::last_model(facade, &run.run_id)? {
        Some((model, Some(_))) => model,
        _ => target.model.id,
    })
}

/// What the manager's own step, whose calls go to `target`, may be told of `child`: the wall as that call will have it.
pub(crate) fn of_step(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    child: &RunRow,
    target: &Target,
) -> Wall {
    match of_run(factory, facade, child) {
        Wall::Near | Wall::Shut if target.endpoint.local => Wall::Near,
        Wall::Near => Wall::Shut,
        // a manager held to local models is on none elsewhere
        Wall::Kept { .. } if !target.endpoint.local => Wall::Shut,
        wall => wall,
    }
}

/// The run of `ctx` as it is stored, and its wall; None outside a run.
///
/// # Errors
///
/// For the model, logged: the run could not be read, so what it may do is not known.
fn of_context(ctx: &TurnContext<'_>) -> Option<Result<(EntityFacade, RunRow, Wall), ToolError>> {
    let run = ctx.run?;
    let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))?;
    let facade = factory.entity()?;
    let read = || {
        let child = quietly(|| load_run(&facade, &run.run_id))?.ok_or_else(|| Error::new("its row is gone"))?;
        let wall = read_of(&factory, &facade, &child)?;
        Ok((facade.clone(), child, wall))
    };
    Some(read().map_err(|error: Error| {
        tracing::error!("agent run {} could not be read for a call of it: {error}", run.run_id);
        let name = &ctx.call.name;
        ToolError::new(
            "unavailable",
            format!("This run could not be read now, so {name} did not run. Try again, or tell the user."),
        )
    }))
}

/// Whether the run of `ctx` is a worker's that keeps to local models under a manager elsewhere, or cannot be read.
pub(crate) fn shut(ctx: &TurnContext<'_>) -> bool {
    of_context(ctx).is_some_and(|read| read.map_or(true, |(.., wall)| wall == Wall::Shut))
}

/// The refusal of a call, or of what goes on with one that waited, that would take what such a worker writes to another
/// system ([`crate::tools::ToolSpec::goes_out`]), a read there too: its user would not see it go, and the manager may
/// read it there. An approval it has fails with it.
pub(crate) fn refuse_out(
    ctx: &mut TurnContext<'_>,
    tool: &dyn AgentTool,
    input: Option<&ToolInput>,
) -> Option<ToolOutcome> {
    if !tool.spec().goes_out {
        return None;
    }
    let unread = match of_context(ctx)? {
        Ok((.., Wall::Shut)) => None,
        Ok(_) => return None,
        Err(unread) => Some(unread),
    };
    let approved = input.and_then(|_| approval::for_call(ctx).ok().flatten());
    if let Some(view) = approved.filter(|view| view.status == approval::ApprovalStatus::Approved) {
        if let Ok(grant) = approval::begin(ctx, &view.approval_id, &view.args) {
            let why = match &unread {
                Some(unread) => unread.instruction.as_str(),
                None => "a local worker under an agent elsewhere calls no other system",
            };
            let why = serde_json::json!({ "error": why });
            approval::finish(ctx, &grant.approval_id, false, &why);
        }
    }
    if let Some(unread) = unread {
        return Some(unread.outcome());
    }
    let name = &tool.spec().name;
    let refusal = ToolError::new(
        "local_worker",
        format!(
            "You keep to local models and the agent that gave you this task does not, so what you write goes to no other \
             system: {name} did not run. Do without it, and say in your answer what is missing."
        ),
    );
    Some(refusal.outcome())
}

/// The refusal of a write of the run of `ctx`, a worker's that keeps to local models under a manager elsewhere. One whose
/// manager is on a local model writes, and holds it to local models from here on: what is written could be read there.
pub(crate) fn refuse_write(ctx: &TurnContext<'_>) -> Option<ToolError> {
    let refusal = || {
        ToolError::new(
            "local_worker",
            format!(
                "You keep to local models and the agent that gave you this task does not, so you change nothing: this call \
                 of {} did not run. Put what you found in your answer; the user reads it.",
                ctx.call.name
            ),
        )
    };
    let (facade, child) = match of_context(ctx)? {
        Ok((_, _, Wall::None | Wall::Kept { .. })) => return None,
        Ok((facade, child, Wall::Near)) => (facade, child),
        Ok(_) => return Some(refusal()),
        Err(unread) => return Some(unread),
    };
    let _lifted = moqui_core::entity::fence::lift();
    hold_manager(&facade, &child).is_err().then(refusal)
}

/// Hold the conversation of the manager of `child` to local models.
fn hold_manager(facade: &EntityFacade, child: &RunRow) -> Result<(), Error> {
    quietly(|| {
        let standing = Standing::of(facade, child)?;
        let manager = standing.manager.ok_or_else(|| Error::new("it has no manager"))?;
        model::hold_local(facade, &manager.run.conversation_id)
    })
    .inspect_err(|error| {
        tracing::error!(
            "the manager of run {} was not held to local models: {error}",
            child.run_id
        )
    })
}

/// Whether the conversation `conversation_id` is closed to the agent the current context works for: it keeps to local
/// models, it is not the agent's own, and what the agent reads goes elsewhere. That is so of a run whose calls do, of one that
/// answers another system (an MCP or A2A client, whatever its own model), and of an agent with no run, an MCP client's read.
/// A run that is let in without keeping to local models itself has the words from then on, so its conversation is held to
/// them, as a manager's is. A person's own session is closed to nothing.
pub(crate) fn closed(facade: &EntityFacade, conversation_id: &str) -> bool {
    let Some(origin) = ExecutionContext::with_current(|ec| ec.agent_origin()).flatten() else {
        return false;
    };
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return true;
    };
    let read = quietly(|| -> Result<bool, Error> {
        let registry = crate::facade(&factory).registry(facade);
        let keeps_local = || model::conversation_keeps_local(&registry, facade, conversation_id);
        let Some(run_id) = &origin.run_id else {
            return keeps_local();
        };
        let reader = load_run(facade, run_id)?.ok_or_else(|| Error::new("the run is gone"))?;
        if reader.conversation_id == conversation_id || !keeps_local()? {
            return Ok(false);
        }
        if matches!(reader.surface, Surface::Mcp | Surface::A2a) {
            return Ok(true);
        }
        if model::run_keeps_local(&registry, facade, run_id) {
            return Ok(false);
        }
        if !at_local(&factory, facade, &reader)? {
            return Ok(true);
        }
        // the agent's read is fenced, and this is the runtime's own record
        let _lifted = moqui_core::entity::fence::lift();
        model::hold_local(facade, &reader.conversation_id)?;
        Ok(false)
    });
    read.unwrap_or_else(|error| {
        tracing::error!(
            "whether agent {} may read conversation {conversation_id} is not known: {error}",
            origin.agent_id
        );
        true
    })
}

#[cfg(test)]
#[path = "wall_tests.rs"]
mod tests;
