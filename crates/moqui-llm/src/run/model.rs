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

//! The model an agent's run calls: its feature's binding, or the tier its user picked, and for a worker's run (one a
//! manager's run called, [`super::workers`]) the manager's model where the worker's own feature is not bound.
//!
//! A worker's conversation stays its manager's for good: a later turn in it, the user's too, is a worker's run. A
//! worker's feature is its `featureId`, else one of its own name. Keeping to local endpoints goes down: a worker of a
//! manager whose agent or feature does is held to them whatever its own binding says, as the manager's task would leave
//! the machine through it. One bound to a model elsewhere then takes its binding's fallback when that is local, else the
//! manager's model, and says so as any fallback does (`fell_back_from`); with no local model the run fails, naming why.

use std::collections::{BTreeMap, BTreeSet};

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::{load_run, quietly, AgentDef, RunRow, CONVERSATION};
use crate::conf::Tier;
use crate::prompt::Surface;
use crate::registry::{Registry, Target, Want};
use crate::text_of;

/// The feature of an agent that names none, on its own.
const DEFAULT_FEATURE: &str = "assist";

/// The feature whose binding gives the agent's model on its own.
pub(crate) fn feature_of(agent: &AgentDef) -> &str {
    agent.feature_id.as_deref().unwrap_or(DEFAULT_FEATURE)
}

/// The feature whose binding gives the agent's model as a worker: one of its own name when it names none.
pub(crate) fn worker_feature(worker: &AgentDef) -> &str {
    worker.feature_id.as_deref().unwrap_or(&worker.agent_id)
}

/// The run that called a worker's run, and its agent.
pub(crate) struct Manager {
    pub run: RunRow,
    pub agent: AgentDef,
}

impl Manager {
    /// The manager of `run`, by the run or its conversation; `None` for a run in a conversation no other run made.
    ///
    /// # Errors
    ///
    /// Returns an error when the rows cannot be read, or the manager or its agent is gone: what it keeps to is not
    /// known then.
    pub(crate) fn of(facade: &EntityFacade, run: &RunRow) -> Result<Option<Self>, Error> {
        let parent = match &run.parent_run_id {
            Some(parent) => Some(parent.clone()),
            None => facade
                .find(CONVERSATION)?
                .eq("conversationId", Value::string(&run.conversation_id))
                .disable_authz()
                .one()?
                .and_then(|row| text_of(&row, "parentRunId")),
        };
        let Some(parent) = parent else {
            return Ok(None);
        };
        let gone = || Error::new("the run that called this one is gone");
        let run = load_run(facade, &parent)?.ok_or_else(gone)?;
        let agent = AgentDef::load(facade, &run.agent_id)?.ok_or_else(gone)?;
        Ok(Some(Self { run, agent }))
    }
}

/// Whether the agent's calls on its own keep to endpoints marked local, by its own setting or its feature's: for a
/// model of a tier the user picked too, which is no longer the feature's.
pub(crate) fn keeps_local(registry: &Registry, agent: &AgentDef) -> bool {
    registry.local_only(Some(feature_of(agent)), agent.local_only)
}

/// [`keeps_local`] of an agent whose run `manager`'s called, if one did: the manager's holds for it too.
pub(crate) fn keeps_local_under(registry: &Registry, agent: &AgentDef, manager: Option<&AgentDef>) -> bool {
    match manager {
        None => keeps_local(registry, agent),
        Some(manager) => {
            registry.local_only(Some(worker_feature(agent)), agent.local_only) || keeps_local(registry, manager)
        }
    }
}

/// The model of `run`, a run of `agent`, and whether its calls keep to local endpoints.
///
/// # Errors
///
/// Returns an error when no model it may use can take a call, or its manager cannot be read.
pub(crate) fn of_run(
    registry: &Registry,
    facade: &EntityFacade,
    agent: &AgentDef,
    run: &RunRow,
) -> Result<(Target, bool), Error> {
    let manager = quietly(|| Manager::of(facade, run))?;
    let target = match &manager {
        Some(manager) => {
            let found = of_worker(registry, agent, &manager.agent, manager.run.tier);
            // a tier picked in the worker's own conversation is for its own runs
            let local_only = keeps_local_under(registry, agent, Some(&manager.agent));
            at_tier(registry, agent, run.tier, local_only, found)
        }
        None => of_agent(registry, agent, run.tier),
    }?;
    let local_only = keeps_local_under(registry, agent, manager.as_ref().map(|manager| &manager.agent));
    Ok((target, local_only))
}

/// Whether the model calls made for run `run_id` outside its own steps (a service its tool calls, the words it searches
/// by) keep to local endpoints, as its steps do. One that cannot be read counts as keeping to them.
pub(crate) fn run_keeps_local(registry: &Registry, facade: &EntityFacade, run_id: &str) -> bool {
    let read = quietly(|| -> Result<bool, Error> {
        let gone = || Error::new("the run or its agent is gone");
        let run = load_run(facade, run_id)?.ok_or_else(gone)?;
        let agent = AgentDef::load(facade, &run.agent_id)?.ok_or_else(gone)?;
        let manager = Manager::of(facade, &run)?;
        Ok(keeps_local_under(
            registry,
            &agent,
            manager.as_ref().map(|manager| &manager.agent),
        ))
    });
    read.unwrap_or_else(|error| {
        tracing::warn!(
            "what agent run {run_id} keeps to could not be read, so its calls keep to local models: {error}"
        );
        true
    })
}

/// The model of an agent on its own: its feature's binding, or with none its tier; when the user `chose` a tier the
/// agent leaves open and the bound model is of another, the first usable model of the chosen tier, at the agent's
/// reasoning level or the binding's.
///
/// # Errors
///
/// Returns an error when no model it may use can take a call.
pub(crate) fn of_agent(registry: &Registry, agent: &AgentDef, chose: Option<Tier>) -> Result<Target, Error> {
    of_agent_held(registry, agent, chose, keeps_local(registry, agent))
}

/// [`of_agent`], held to local endpoints when `local_only`.
///
/// # Errors
///
/// Returns an error when no model it may use can take a call.
pub(crate) fn of_agent_held(
    registry: &Registry,
    agent: &AgentDef,
    chose: Option<Tier>,
    local_only: bool,
) -> Result<Target, Error> {
    let bound = registry.resolve(&Want {
        feature: Some(feature_of(agent)),
        tier: agent.tier,
        reasoning: agent.reasoning,
        local_only,
        ..Want::default()
    });
    at_tier(registry, agent, chose, local_only, bound)
}

/// `bound`, or when the user `chose` a tier `agent` leaves open and it is of another, the first usable model of that.
fn at_tier(
    registry: &Registry,
    agent: &AgentDef,
    chose: Option<Tier>,
    local_only: bool,
    bound: Result<Target, Error>,
) -> Result<Target, Error> {
    let Some(tier) = chose.filter(|_| agent.tier.is_none()) else {
        return bound;
    };
    if bound.as_ref().is_ok_and(|target| target.model.tier == tier) {
        return bound;
    }
    match registry.tier_model(tier, local_only) {
        Some(model_id) => registry.resolve(&Want {
            model: Some(model_id),
            reasoning: agent
                .reasoning
                .or_else(|| bound.as_ref().ok().map(|target| target.reasoning)),
            local_only,
            ..Want::default()
        }),
        None => bound,
    }
}

/// The model of `worker` called by a run of `manager`, whose user picked `chose`: its own feature's binding, with none
/// its tier, with neither the manager's model. The worker's own reasoning level holds for each.
///
/// # Errors
///
/// Returns an error when no model it may use can take a call.
pub(crate) fn of_worker(
    registry: &Registry,
    worker: &AgentDef,
    manager: &AgentDef,
    chose: Option<Tier>,
) -> Result<Target, Error> {
    let local_only = keeps_local_under(registry, worker, Some(manager));
    let managers = || {
        of_agent_held(registry, manager, chose, local_only).map(|mut target| {
            target.reasoning = worker.reasoning.unwrap_or(target.reasoning);
            target
        })
    };
    let feature = worker_feature(worker);
    let found = if registry.bindings.contains_key(feature) || worker.tier.is_some() {
        let own = |local_only: bool| {
            registry.resolve(&Want {
                feature: Some(feature),
                tier: worker.tier,
                reasoning: worker.reasoning,
                local_only,
                ..Want::default()
            })
        };
        own(local_only).or_else(|error| {
            // a model of its own that only the manager's rule refuses: the manager's, which is local
            let held = local_only && !registry.local_only(Some(feature), worker.local_only);
            let Some(elsewhere) = held.then(|| own(false).ok()).flatten() else {
                return Err(error);
            };
            let mut target = managers()?;
            target.fell_back_from = Some(elsewhere.fell_back_from.unwrap_or(elsewhere.model.id));
            Ok(target)
        })
    } else {
        managers()
    };
    found.map_err(|error| {
        if !local_only {
            return error;
        }
        let whose = if keeps_local(registry, manager) {
            "its manager"
        } else {
            "it"
        };
        Error::new(format!(
            "agent {} keeps to local models, as {whose} does, and none can take its calls: {error}",
            worker.agent_id
        ))
    })
}

/// A way an agent is run: on its own, or as a worker of `manager`.
pub(crate) struct Way {
    pub manager: Option<String>,
    pub target: Result<Target, Error>,
}

/// The model the agent would run on now, for each way it is run, with no tier picked: on its own, then under each
/// manager that names it. A worker whose own feature is not bound has no model on its own, which is left out. None for
/// an agent that calls no model (the MCP server's).
///
/// # Errors
///
/// Returns an error when the agents cannot be read.
pub(crate) fn ways(registry: &Registry, facade: &EntityFacade, agent: &AgentDef) -> Result<Vec<Way>, Error> {
    if !agent.surfaces.is_empty() && agent.surfaces.iter().all(|surface| *surface == Surface::Mcp) {
        return Ok(Vec::new());
    }
    let under: Vec<Way> = enabled(facade)?
        .iter()
        .filter(|manager| manager.agent_id != agent.agent_id && manager.allowed_workers.contains(&agent.agent_id))
        .map(|manager| Way {
            manager: Some(manager.agent_id.clone()),
            target: of_worker(registry, agent, manager, None),
        })
        .collect();
    let alone = of_agent(registry, agent, None);
    let mut out = Vec::new();
    if under.is_empty() || alone.is_ok() {
        out.push(Way {
            manager: None,
            target: alone,
        });
    }
    out.extend(under);
    Ok(out)
}

/// The agents of a feature that gives workers their model, and the agents that call them.
#[derive(Default)]
pub(crate) struct WorkerFeature {
    pub workers: BTreeSet<String>,
    pub managers: BTreeSet<String>,
    /// The tiers those workers name, which an unbound feature goes by before the manager's model.
    pub tiers: BTreeSet<Tier>,
}

/// The features of the agents some agent names in its `allowedWorkers`, by feature.
///
/// # Errors
///
/// Returns an error when the agents cannot be read.
pub(crate) fn worker_features(facade: &EntityFacade) -> Result<BTreeMap<String, WorkerFeature>, Error> {
    let agents = enabled(facade)?;
    let mut out: BTreeMap<String, WorkerFeature> = BTreeMap::new();
    for manager in &agents {
        for worker in agents
            .iter()
            .filter(|worker| worker.agent_id != manager.agent_id && manager.allowed_workers.contains(&worker.agent_id))
        {
            let feature = out.entry(worker_feature(worker).to_string()).or_default();
            feature.workers.insert(worker.agent_id.clone());
            feature.managers.insert(manager.agent_id.clone());
            feature.tiers.extend(worker.tier);
        }
    }
    Ok(out)
}

/// The agents that are not disabled, by id.
fn enabled(facade: &EntityFacade) -> Result<Vec<AgentDef>, Error> {
    let rows = facade
        .find("moqui.agent.AgentDefinition")?
        .order_by("agentId", false)
        .use_cache(true)
        .disable_authz()
        .list()?;
    Ok(rows
        .values()
        .iter()
        .map(AgentDef::of)
        .filter(|agent| !agent.disabled)
        .collect())
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
