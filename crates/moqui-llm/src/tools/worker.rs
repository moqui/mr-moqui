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

//! Worker agents (plans/archive/LLM-A2A-Assist2.md AS30): `agent__<id>`, one for each agent the run's agent names in
//! `allowedWorkers`, in the lazy catalog ([`super::catalog`]), so the model finds them with `find_tools` and calls them
//! through `run_tool` with a message.
//!
//! The call starts a child run of the worker on the agent pool: the requesting user's, narrowed by the worker's role
//! group (and as the manager is), in a conversation of its own that names the manager run (`parentRunId`), which the
//! user's history leaves out. The manager pauses (`Worker`, `pauseRef` the child run) and goes on when the child ends
//! ([`crate::run::workers`]): the child's answer, wrapped as untrusted text, is the tool's result, and its tokens and
//! cost are charged to the manager. The child's caps are what the manager has left, within its own agent's. Its
//! approvals and questions show in the manager's conversation and are decided there as any are. One level only: a
//! worker's run calls no workers.

use std::sync::Arc;

use rust_decimal::Decimal;
use serde_json::{json, Value as Json};

use super::catalog::{Entry, Target};
use super::format::ToolError;
use super::schema::{object, Property};
use super::{AgentTool, Classification, Pause, PauseKind, ToolInput, ToolOutcome, ToolPolicy, ToolSpec};
use crate::run::context::TurnContext;
use crate::run::{AgentDef, RunLimits};
use crate::text_of;
use moqui_core::entity::EntityFacade;

/// The prefix of a worker tool's name.
pub const PREFIX: &str = "agent__";
/// The longest message a manager sends a worker.
const MESSAGE_MAX: usize = 64_000;

/// The worker tools of `agent_id`: one for each agent its `allowedWorkers` names that is there and not disabled (and
/// not itself), marked with whether `policy` offers it.
pub fn entries(facade: &EntityFacade, agent_id: &str, policy: &ToolPolicy) -> Vec<Entry> {
    let Some(agent) = crate::run::quietly(|| AgentDef::load(facade, agent_id)).ok().flatten() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for worker_id in &agent.allowed_workers {
        if worker_id == agent_id {
            continue;
        }
        let Some(worker) = crate::run::quietly(|| AgentDef::load(facade, worker_id))
            .ok()
            .flatten()
            .filter(|worker| !worker.disabled)
        else {
            tracing::warn!("agent {agent_id} names worker {worker_id}, which is not an enabled agent");
            continue;
        };
        let tool = WorkerTool::new(&worker);
        let name = tool.0.name.clone();
        let refusal = super::catalog::policy_refusal(policy, &name, Classification::Read);
        out.push(Entry {
            name,
            title: tool.0.title.clone(),
            description: tool.0.description.clone(),
            classification: Classification::Read,
            allowed: refusal.is_none(),
            refusal,
            target: Target::AddOn(Arc::new(tool)),
        });
    }
    out
}

/// A worker tool: its spec and the worker agent's id and name.
pub struct WorkerTool(ToolSpec, String, String);

impl WorkerTool {
    fn new(worker: &AgentDef) -> Self {
        let name = format!("{PREFIX}{}", worker.agent_id);
        let label = if worker.name.is_empty() { worker.agent_id.clone() } else { worker.name.clone() };
        let about = worker
            .row
            .as_ref()
            .and_then(|row| text_of(row, "description"))
            .map(|text| format!(" It says of itself: {}", crate::prompt::one_line(&text, 300)))
            .unwrap_or_default();
        let mut spec = ToolSpec::new(
            &name,
            &format!(
                "Hand a task to the agent {label}, which works on it alone and answers; this run waits for it.{about}"
            ),
            object(&[Property::required(
                "message",
                "string",
                "The task, with everything it needs: it sees nothing else of this conversation",
            )]),
            Classification::Read,
        );
        spec.title = label.clone();
        spec.lazy = true;
        spec.may_pause = true;
        Self(spec, worker.agent_id.clone(), label)
    }
}

/// The caps of a worker's run: what the manager has left of its tokens, cost and seconds (its own agent's caps are
/// applied over these when the run starts, as a caller's caps only lower them).
#[must_use]
pub fn child_limits(budget: &crate::run::Budget, elapsed_ms: i64) -> RunLimits {
    let caps = &budget.caps;
    let spent_tokens = budget.tokens.saturating_add(budget.tool_tokens);
    let spent_cost = budget.cost + budget.tool_cost;
    RunLimits {
        max_steps: None,
        max_tool_calls: None,
        max_tokens: caps.max_tokens.map(|max| max.saturating_sub(spent_tokens).max(1)),
        max_cost: caps
            .max_cost
            .map(|max| (max - spent_cost).max(Decimal::new(1, 4))),
        max_run_seconds: caps
            .max_run_seconds
            .map(|max| max.saturating_sub(u64::try_from(elapsed_ms.max(0) / 1000).unwrap_or(0)).max(1)),
    }
}

impl AgentTool for WorkerTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        super::title::text(args, "message").map(str::to_string)
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let message = args
            .get("message")
            .and_then(Json::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if message.is_empty() || message.chars().count() > MESSAGE_MAX {
            return ToolError::new(
                "arguments",
                format!("Call {} with message, the task (at most {MESSAGE_MAX} characters).", self.0.name),
            )
            .outcome();
        }
        let Some(run) = ctx.run else {
            return ToolError::new("no_run", "A worker is called only from a run.").outcome();
        };
        let started = crate::run::workers::start(
            &run.run_id,
            &self.1,
            &message,
            child_limits(ctx.budget, ctx.budget.active_ms),
        );
        match started {
            Ok(child_run_id) => ToolOutcome::Pause(Pause {
                kind: PauseKind::Worker,
                reference: child_run_id.clone(),
                expires: None,
                event: Some((
                    "worker.started".to_string(),
                    json!({"runId": run.run_id, "workerRunId": child_run_id, "agentId": self.1, "name": self.2}),
                )),
            }),
            Err(why) => ToolError::new("worker", why).outcome(),
        }
    }

    fn resume(&self, _ctx: &mut TurnContext<'_>, _args: Json, input: &ToolInput) -> ToolOutcome {
        let data = input.data.clone().unwrap_or(Json::Null);
        if data.get("workerRunId").and_then(Json::as_str).is_none() {
            return ToolError::new(
                "worker",
                format!("The worker {} did not answer; the run went on without it.", self.2),
            )
            .outcome();
        }
        // the child's spend was added to this run's totals when it ended (crate::run::workers)
        let state = data.get("state").and_then(Json::as_str).unwrap_or_default();
        if state != "TASK_STATE_COMPLETED" {
            return ToolError::new(
                "worker",
                format!(
                    "The worker {} ended without an answer ({}). {}",
                    self.2,
                    state.trim_start_matches("TASK_STATE_").to_lowercase(),
                    crate::prompt::one_line(&input.text, 300)
                ),
            )
            .outcome();
        }
        ToolOutcome::text(crate::prompt::untrusted(&format!("agent:{}", self.1), &input.text))
    }
}

/// The names a worker tool may have (reserved from tool exposures as the A2A delegates' are).
#[must_use]
pub fn is_worker_name(name: &str) -> bool {
    name.starts_with(PREFIX)
}
