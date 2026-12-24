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

use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use rust_decimal::Decimal;

use super::{load_run, quietly, AgentDef, RunRow, StartRequest, CONVERSATION};
use crate::conf::Tier;
use crate::prompt::Surface;
use crate::registry::{Registry, Target, Want};
use crate::{flag_of, text_of};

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

/// Whether an agent only answers MCP clients, and so calls no model.
fn only_serves_mcp(agent: &AgentDef) -> bool {
    !agent.surfaces.is_empty() && agent.surfaces.iter().all(|surface| *surface == Surface::Mcp)
}

/// The run that called a worker's run, and its agent.
pub(crate) struct Manager {
    pub run: RunRow,
    pub agent: AgentDef,
}

/// What a run's model goes by beside its own agent.
pub(crate) struct Standing {
    /// The run that called it, by the run or its conversation; `None` in a conversation no other run made.
    pub manager: Option<Manager>,
    /// Its conversation, or its manager's, has words of a run that kept to local models
    /// (`AgentConversation.localOnly`, [`started_local`]).
    held: bool,
    /// Its conversation, or its manager's, is private: a local model takes its calls while one can ([`crate::private`]).
    private: bool,
    /// It was private and its user took that back, which holds it to local models: any of them, as before.
    was_private: bool,
}

/// What the calls of a run keep to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Keeps {
    /// Nothing: its model is where its binding says.
    Free,
    /// Local endpoints, by a rule: with none the run fails.
    Local,
    /// Local endpoints while one can take them, as its conversation is private.
    Private,
}

impl Keeps {
    pub(crate) fn is_local(self) -> bool {
        self != Keeps::Free
    }
}

impl Standing {
    /// What `run` goes by.
    ///
    /// # Errors
    ///
    /// Returns an error when the rows cannot be read, or the manager or its agent is gone: what it keeps to is not
    /// known then.
    pub(crate) fn of(facade: &EntityFacade, run: &RunRow) -> Result<Self, Error> {
        Self::in_conversation(facade, &run.conversation_id, run.parent_run_id.clone())
    }

    /// What a run of the conversation goes by, called by the run `parent` where that is another than made it.
    fn in_conversation(facade: &EntityFacade, conversation_id: &str, parent: Option<String>) -> Result<Self, Error> {
        let (named, mut held, mut marked) = conversation_of(facade, conversation_id)?;
        let Some(parent) = parent.or(named) else {
            return Ok(Self {
                manager: None,
                held,
                private: marked == Some(true),
                was_private: marked == Some(false),
            });
        };
        let gone = || {
            Error::new(
                "the conversation that gave this worker its task is gone, and with it what its models are to keep to: \
                 start a new conversation",
            )
        };
        let run = load_run(facade, &parent)?.ok_or_else(gone)?;
        let agent = AgentDef::load(facade, &run.agent_id)?.ok_or_else(gone)?;
        let (_, managers_held, managers_mark) = conversation_of(facade, &run.conversation_id)?;
        held |= managers_held;
        marked = marked.max(managers_mark);
        Ok(Self {
            manager: Some(Manager { run, agent }),
            held,
            private: marked == Some(true),
            was_private: marked == Some(false),
        })
    }

    /// Whether the calls of a run of `agent` keep to endpoints marked local: by its own rule, its manager's or its
    /// conversation's, or as a private one's do while a local model can take them.
    pub(crate) fn keeps_local(&self, registry: &Registry, agent: &AgentDef) -> bool {
        self.ruled_local(registry, agent) || (self.private && self.private_model(registry, agent, None).is_some())
    }

    /// [`Self::keeps_local`] by a rule, which no missing model lifts.
    fn ruled_local(&self, registry: &Registry, agent: &AgentDef) -> bool {
        self.held || keeps_local_under(registry, agent, self.manager.as_ref().map(|manager| &manager.agent))
    }

    /// The model of a run of `agent` whose user picked `chose`, held to local endpoints when `local_only`.
    fn model(
        &self,
        registry: &Registry,
        agent: &AgentDef,
        chose: Option<Tier>,
        local_only: bool,
    ) -> Result<Target, Error> {
        match &self.manager {
            Some(manager) => {
                let found = of_worker_held(registry, agent, &manager.agent, manager.run.tier, local_only);
                // a tier picked in the worker's own conversation is for its own runs
                at_tier(registry, agent, chose, local_only, found)
            }
            None => of_agent_held(registry, agent, chose, local_only),
        }
    }

    /// The model elsewhere that takes the calls of a private conversation, when no local one can and no rule forbids it.
    fn elsewhere_only(&self, registry: &Registry, agent: &AgentDef) -> Option<Target> {
        if self.ruled_local(registry, agent) || self.private_model(registry, agent, None).is_some() {
            return None;
        }
        self.model(registry, agent, None, false).ok()
    }

    /// The local model that takes the calls of a private conversation: what its binding has there, else any, which stands
    /// in for the one bound and says so.
    fn private_model(&self, registry: &Registry, agent: &AgentDef, chose: Option<Tier>) -> Option<Target> {
        self.model(registry, agent, chose, true).ok().or_else(|| {
            let bound = self.model(registry, agent, chose, false).ok();
            let tier = bound.as_ref().map_or_else(Tier::default, |target| target.model.tier);
            let reasoning = bound.as_ref().map(|target| target.reasoning).unwrap_or_default();
            registry.any_local(tier, reasoning).map(|mut target| {
                if let Some(bound) = bound {
                    target.fell_back_from = Some(bound.fell_back_from.unwrap_or(bound.model.id));
                    target.feature = bound.feature;
                }
                target
            })
        })
    }
}

/// The model that answered the last step of a run, and the one it answered in place of; none before its first.
///
/// # Errors
///
/// Returns an error when the row cannot be read.
pub(crate) fn last_model(facade: &EntityFacade, run_id: &str) -> Result<Option<(String, Option<String>)>, Error> {
    let steps = facade
        .find("moqui.agent.AgentRunStep")?
        .eq("agentRunId", Value::string(run_id))
        .order_by("stepSeq", true)
        .limit(1)
        .disable_authz()
        .list()?;
    Ok(steps
        .values()
        .first()
        .and_then(|step| Some((text_of(step, "modelId")?, text_of(step, "fellBackFromModelId")))))
}

/// The run that made a conversation, for a worker's.
///
/// # Errors
///
/// Returns an error when the row cannot be read.
pub(crate) fn manager_of(facade: &EntityFacade, conversation_id: &str) -> Result<Option<String>, Error> {
    Ok(conversation_of(facade, conversation_id)?.0)
}

/// The run that made a conversation, for a worker's, whether it is held to local models, and whether it is private
/// (false: it was).
fn conversation_of(
    facade: &EntityFacade,
    conversation_id: &str,
) -> Result<(Option<String>, bool, Option<bool>), Error> {
    let row = facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .disable_authz()
        .one()?;
    Ok(row.map_or((None, false, None), |row| {
        (
            text_of(&row, "parentRunId"),
            flag_of(&row, "localOnly") == Some(true),
            flag_of(&row, "isPrivate"),
        )
    }))
}

/// Whether a run made by `request` from the current context holds its conversation to local models: the context works
/// for a run that keeps to them, whose words the request carries. Not a worker's, which follows its manager as that
/// is; nor one that answers what is there for all ([`StartRequest::answers_all`]).
pub(crate) fn started_local(llm: &crate::LlmFacade, facade: &EntityFacade, request: &StartRequest) -> bool {
    let exempt = request.parent_run_id.is_some() || request.answers_all;
    !exempt && context_run().is_some_and(|run_id| run_keeps_local(&llm.registry(facade), facade, &run_id))
}

/// The agent run the current context works for.
pub(crate) fn context_run() -> Option<String> {
    ExecutionContext::with_current(|ec| ec.agent_origin())
        .flatten()
        .and_then(|origin| origin.run_id)
}

/// Hold a conversation to local models from its next step on.
///
/// # Errors
///
/// Returns an error when the row cannot be written.
pub(crate) fn hold_local(facade: &EntityFacade, conversation_id: &str) -> Result<(), Error> {
    facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .disable_authz()
        .update_all([("localOnly".to_string(), Value::string("Y"))])?;
    Ok(())
}

/// Whether the agent's calls on its own keep to endpoints marked local, by its own setting or its feature's: for a
/// model of a tier the user picked too, which is no longer the feature's. An agent that calls no model and names no
/// feature goes by its own setting alone.
pub(crate) fn keeps_local(registry: &Registry, agent: &AgentDef) -> bool {
    let feature = (agent.feature_id.is_some() || !only_serves_mcp(agent)).then(|| feature_of(agent));
    registry.local_only(feature, agent.local_only)
}

/// [`keeps_local`] of an agent whose run `manager`'s called, if one did: the manager's holds for it too.
fn keeps_local_under(registry: &Registry, agent: &AgentDef, manager: Option<&AgentDef>) -> bool {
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
/// Returns an error when no model it may use can take a call, or what it goes by cannot be read.
pub(crate) fn of_run(
    registry: &Registry,
    facade: &EntityFacade,
    agent: &AgentDef,
    run: &RunRow,
) -> Result<(Target, bool), Error> {
    of_run_kept(registry, facade, agent, run).map(|(target, keeps)| (target, keeps.is_local()))
}

/// [`of_run`], with what its calls keep to.
///
/// # Errors
///
/// As [`of_run`].
pub(crate) fn of_run_kept(
    registry: &Registry,
    facade: &EntityFacade,
    agent: &AgentDef,
    run: &RunRow,
) -> Result<(Target, Keeps), Error> {
    let standing = quietly(|| Standing::of(facade, run))?;
    let ruled = standing.ruled_local(registry, agent);
    if !ruled && standing.private {
        return match standing.private_model(registry, agent, run.tier) {
            Some(target) => Ok((target, Keeps::Private)),
            None => Ok((standing.model(registry, agent, run.tier, false)?, Keeps::Free)),
        };
    }
    let found = standing.model(registry, agent, run.tier, ruled).or_else(|error| {
        let any = (standing.held && standing.was_private).then(|| standing.private_model(registry, agent, run.tier));
        any.flatten().ok_or(error)
    });
    let target = found.map_err(|error| {
        if !standing.held {
            return error;
        }
        Error::new(format!(
            "this conversation has words of an agent that keeps to local models, so it keeps to them too: start a \
             new conversation ({error})"
        ))
    })?;
    Ok((target, if ruled { Keeps::Local } else { Keeps::Free }))
}

/// Where the calls of `run` would go but for its conversation being private, for one whose local model does not answer.
pub(crate) fn elsewhere(registry: &Registry, facade: &EntityFacade, agent: &AgentDef, run: &RunRow) -> Option<Target> {
    let standing = quietly(|| Standing::of(facade, run)).ok()?;
    let target = standing.model(registry, agent, run.tier, false).ok()?;
    (!target.endpoint.local).then_some(target)
}

/// Where the calls of a conversation go once it is private and no local model can take them; None while one can, when its
/// rule holds it to local ones, and when no model can be told.
///
/// # Errors
///
/// Returns an error when what it goes by cannot be read.
pub(crate) fn private_elsewhere(
    registry: &Registry,
    facade: &EntityFacade,
    conversation_id: &str,
    agent: &AgentDef,
) -> Result<Option<Target>, Error> {
    let standing = Standing::in_conversation(facade, conversation_id, None)?;
    Ok(standing.elsewhere_only(registry, agent))
}

/// [`private_elsewhere`] for a conversation of `agent` that has not started.
pub(crate) fn private_elsewhere_new(registry: &Registry, agent: &AgentDef) -> Option<Target> {
    let standing = Standing {
        manager: None,
        held: false,
        private: true,
        was_private: false,
    };
    standing.elsewhere_only(registry, agent)
}

/// Whether the runs of a conversation keep to local endpoints.
///
/// # Errors
///
/// Returns an error when what they go by cannot be read.
pub(crate) fn conversation_keeps_local(
    registry: &Registry,
    facade: &EntityFacade,
    conversation_id: &str,
) -> Result<bool, Error> {
    let agent_id = facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .disable_authz()
        .one()?
        .and_then(|row| text_of(&row, "agentId"));
    let standing = Standing::in_conversation(facade, conversation_id, None)?;
    let agent = match agent_id {
        Some(id) => AgentDef::load(facade, &id)?,
        None => None,
    };
    Ok(agent.map_or(standing.held, |agent| standing.keeps_local(registry, &agent)))
}

/// [`conversation_keeps_local`]; one that cannot be read counts as keeping to them.
pub(crate) fn conversation_held(registry: &Registry, facade: &EntityFacade, conversation_id: &str) -> bool {
    quietly(|| conversation_keeps_local(registry, facade, conversation_id)).unwrap_or_else(|error| {
        tracing::warn!(
            "what conversation {conversation_id} keeps to could not be read, so its words keep to local models: {error}"
        );
        true
    })
}

/// Whether the model calls made for run `run_id` outside its own steps (a service its tool calls, the words it searches
/// by) keep to local endpoints, as its steps do. One that cannot be read counts as keeping to them.
pub(crate) fn run_keeps_local(registry: &Registry, facade: &EntityFacade, run_id: &str) -> bool {
    let read = quietly(|| -> Result<bool, Error> {
        let gone = || Error::new("the run or its agent is gone");
        let run = load_run(facade, run_id)?.ok_or_else(gone)?;
        let agent = AgentDef::load(facade, &run.agent_id)?.ok_or_else(gone)?;
        Ok(Standing::of(facade, &run)?.keeps_local(registry, &agent))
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
fn of_worker(registry: &Registry, worker: &AgentDef, manager: &AgentDef, chose: Option<Tier>) -> Result<Target, Error> {
    let local_only = keeps_local_under(registry, worker, Some(manager));
    of_worker_held(registry, worker, manager, chose, local_only)
}

/// What `tokens` read by the model of the worker `worker_id` cost under the run `manager`, as far as its price is known;
/// nothing for one that cannot be read, which its start then says.
pub(super) fn cost_of_reading(facade: &EntityFacade, worker_id: &str, manager: &RunRow, tokens: u64) -> Decimal {
    let read = || -> Option<Decimal> {
        let registry = ExecutionContext::with_current(|ec| crate::facade(ec.factory()).registry(facade))?;
        let agent = |id: &str| AgentDef::load(facade, id).ok().flatten();
        let target = of_worker(&registry, &agent(worker_id)?, &agent(&manager.agent_id)?, manager.tier).ok()?;
        Some(target.model.prices.input? * Decimal::from(tokens) / Decimal::from(1_000_000))
    };
    quietly(read).unwrap_or_default()
}

/// [`of_worker`], held to local endpoints when `local_only`.
fn of_worker_held(
    registry: &Registry,
    worker: &AgentDef,
    manager: &AgentDef,
    chose: Option<Tier>,
    local_only: bool,
) -> Result<Target, Error> {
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
    if only_serves_mcp(agent) {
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
pub(crate) mod tests;
