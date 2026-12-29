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

//! What a tool is handed ([`TurnContext`], plan 4.4): the run, the user, the agent, the surface and its capabilities,
//! the budget, the cancel token and the event sink, the screen session, the approvals and the spill. Nothing hides in
//! thread-locals but the loop-guard origin on the execution context ([`moqui_core::context::AgentOrigin`]).

use std::marker::PhantomData;

use moqui_lib::error::Error;
use moqui_lib::object::Value;
use rust_decimal::Decimal;

use super::events::EventSink;
use crate::conf::{LimitsConf, ReasoningLevel, Tier};
use crate::prompt::Surface;
use crate::provider::CancelToken;
use crate::tools::{ApprovalMode, Classification, ClientCaps, ToolRule};
use crate::{decimal_of, flag_of, int_of, text_of};
use moqui_core::entity::{EntityFacade, EntityValue};

/// The run a tool call belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunRef {
    pub run_id: String,
    pub conversation_id: String,
    pub step_seq: i64,
}

/// The user a run works for, as whom its tools run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserRef {
    pub user_id: String,
    pub username: String,
}

/// The surfaces of an agent whose `surfaces` is empty: the interactive ones a person sits at.
pub const DEFAULT_SURFACES: [Surface; 2] = [Surface::Drawer, Surface::Tui];

/// An agent (`AgentDefinition`), as a run reads it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentDef {
    pub agent_id: String,
    pub name: String,
    pub role_group_id: Option<String>,
    pub run_as_user_id: Option<String>,
    pub feature_id: Option<String>,
    pub tier: Option<Tier>,
    pub reasoning: Option<ReasoningLevel>,
    /// Empty is [`DEFAULT_SURFACES`].
    pub surfaces: Vec<Surface>,
    pub start_path: Option<String>,
    /// Who it is offered to besides those who may use agents (`usePermissionId`, [`Self::offered_to`]).
    pub use_permission_id: Option<String>,
    /// It is reached by its name only (`isListed` N): no list to pick from has it, and none starts with it.
    pub unlisted: bool,
    /// The screens its `screen` tool may be at (`screenPaths`, [`Self::may_be_at`]); empty is any.
    pub screen_paths: Vec<String>,
    pub max_steps: Option<u32>,
    pub max_tool_calls: Option<u32>,
    pub max_tokens: Option<u64>,
    pub max_cost: Option<Decimal>,
    pub max_run_seconds: Option<u64>,
    /// The window its work needs (`minContextWindow`): assumed for a model that gives none, and a model with less is
    /// flagged in the drawer's context meter.
    pub min_context_window: Option<u64>,
    pub local_only: bool,
    pub disabled: bool,
    /// The canvas dialects it may write (`canvasDialects`); empty is OpenUI Lang only.
    pub canvas_dialects: Vec<String>,
    /// The kinds of work it does (`constitutionDomains`, such as `dev`): its prompt gets the Constitution's
    /// application notes for them. Empty is none.
    pub constitution_domains: Vec<String>,
    /// The agents it may give tasks to as workers (`allowedWorkers`, [`crate::tools::tasks`]).
    pub allowed_workers: Vec<String>,
    /// The modes it has besides Manual (`modes`), which the user chooses among ([`crate::approval::mode::offered`]).
    pub modes: Vec<crate::approval::mode::Mode>,
    /// The row, for what a later phase reads of it (instructions, requireSkill).
    pub row: Option<EntityValue>,
}

impl AgentDef {
    /// The agent `agent_id`, or `None` when there is none.
    ///
    /// # Errors
    ///
    /// Returns an error when the row cannot be read.
    pub fn load(facade: &EntityFacade, agent_id: &str) -> Result<Option<Self>, Error> {
        let row = facade
            .find("moqui.agent.AgentDefinition")?
            .eq("agentId", Value::string(agent_id))
            .use_cache(true)
            .disable_authz()
            .one()?;
        Ok(row.map(|row| Self::of(&row)))
    }

    pub fn of(row: &EntityValue) -> Self {
        let positive = |field: &str| int_of(row, field).filter(|n| *n > 0);
        Self {
            agent_id: text_of(row, "agentId").unwrap_or_default(),
            name: text_of(row, "agentName").unwrap_or_default(),
            role_group_id: text_of(row, "roleGroupId"),
            run_as_user_id: text_of(row, "runAsUserId"),
            feature_id: text_of(row, "featureId"),
            tier: text_of(row, "tier").and_then(|tier| Tier::parse(&tier)),
            reasoning: text_of(row, "reasoningLevel").and_then(|level| ReasoningLevel::parse(&level)),
            surfaces: text_of(row, "surfaces")
                .map(|list| list.split(',').filter_map(Surface::parse).collect())
                .unwrap_or_default(),
            start_path: text_of(row, "startPath"),
            use_permission_id: text_of(row, "usePermissionId"),
            unlisted: flag_of(row, "isListed") == Some(false),
            screen_paths: text_of(row, "screenPaths")
                .map(|list| {
                    list.split(',')
                        .map(str::trim)
                        .filter(|path| !path.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            max_steps: positive("maxSteps").and_then(|n| u32::try_from(n).ok()),
            max_tool_calls: positive("maxToolCalls").and_then(|n| u32::try_from(n).ok()),
            max_tokens: positive("maxTokens").and_then(|n| u64::try_from(n).ok()),
            max_cost: decimal_of(row, "maxCost").filter(|cost| *cost > Decimal::ZERO),
            max_run_seconds: positive("maxRunSeconds").and_then(|n| u64::try_from(n).ok()),
            min_context_window: positive("minContextWindow").and_then(|n| u64::try_from(n).ok()),
            local_only: flag_of(row, "localOnly") == Some(true),
            disabled: flag_of(row, "disabled") == Some(true),
            canvas_dialects: text_of(row, "canvasDialects")
                .map(|list| {
                    list.split(',')
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            constitution_domains: text_of(row, "constitutionDomains")
                .map(|list| crate::constitution::document::domains_of(&list))
                .unwrap_or_default(),
            allowed_workers: text_of(row, "allowedWorkers")
                .map(|list| {
                    list.split(',')
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            modes: text_of(row, "modes")
                .map(|list| list.split(',').filter_map(crate::approval::mode::Mode::parse).collect())
                .unwrap_or_default(),
            row: Some(row.clone()),
        }
    }

    /// Whether it serves `surface`: one its `surfaces` names, and with none named only the interactive defaults, the
    /// drawer and the terminal; a chat room, A2A, MCP or a job must be named.
    pub fn serves(&self, surface: Surface) -> bool {
        if self.surfaces.is_empty() {
            return DEFAULT_SURFACES.contains(&surface);
        }
        self.surfaces.contains(&surface)
    }

    /// Whether `user_id` is offered it: one that names no `usePermissionId` is offered to all who may use agents, any
    /// other to those whose groups grant that permission, whatever they turned off for agents. A grant that cannot be
    /// read counts as none (logged). To a user it is not offered to it is as an agent that is not there.
    pub fn offered_to(&self, user_id: &str) -> bool {
        let Some(permission) = &self.use_permission_id else {
            return true;
        };
        moqui_core::user::withhold::granted_whatever_withheld(user_id, permission).unwrap_or_else(|error| {
            tracing::error!(
                "whether user {user_id} is offered agent {} (the permission {permission}) could not be read, so they \
                 are not: {error}",
                self.agent_id
            );
            false
        })
    }

    /// Whether its `screen` tool may be at `path`: under one of its `screenPaths`, by whole names; any when it has
    /// none. It keeps the agent to its work. What the user may see is still for their own grants to say.
    pub fn may_be_at(&self, path: &str) -> bool {
        self.screen_paths.is_empty()
            || self
                .screen_paths
                .iter()
                .any(|above| crate::screen::is_under(above, path))
    }

    /// Whether it may write canvases of `dialect`: those its `canvasDialects` name, and with none named only OpenUI
    /// Lang. Vue SFC is off unless an agent names it (plan 4.10: generated code in a frame that may still navigate).
    pub fn allows_dialect(&self, dialect: &str) -> bool {
        if self.canvas_dialects.is_empty() {
            return dialect == "openui";
        }
        self.canvas_dialects.iter().any(|name| name == dialect)
    }

    /// The role groups that bound its tools; none is no bound.
    pub fn role_groups(&self) -> Vec<String> {
        self.role_group_id.iter().cloned().collect()
    }
}

/// The caps a run starts with: the agent's, else the conf's, with the user's turns in place of the step cap on their own
/// surfaces; a caller may lower them, never raise them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunLimits {
    pub max_steps: Option<u32>,
    pub max_tool_calls: Option<u32>,
    pub max_tokens: Option<u64>,
    pub max_cost: Option<Decimal>,
    pub max_run_seconds: Option<u64>,
}

impl RunLimits {
    /// The agent's caps, else the conf's (steps, run seconds), each lowered to `asked` when that is lower. `user_steps`
    /// (the user's turns, [`crate::turns::user_turns`]) replaces the agent's or the conf's step cap.
    pub fn of(agent: &AgentDef, limits: &LimitsConf, asked: &RunLimits, user_steps: Option<u32>) -> Self {
        fn lower<T: PartialOrd + Copy>(base: Option<T>, asked: Option<T>) -> Option<T> {
            match (base, asked) {
                (Some(base), Some(asked)) if asked < base => Some(asked),
                (None, Some(asked)) => Some(asked),
                (base, _) => base,
            }
        }
        Self {
            max_steps: lower(
                user_steps.or(agent.max_steps).or(Some(limits.max_steps)),
                asked.max_steps,
            ),
            max_tool_calls: lower(agent.max_tool_calls, asked.max_tool_calls),
            max_tokens: lower(agent.max_tokens, asked.max_tokens),
            max_cost: lower(agent.max_cost, asked.max_cost),
            max_run_seconds: lower(
                agent.max_run_seconds.or(Some(limits.max_run_seconds)),
                asked.max_run_seconds,
            ),
        }
    }
}

/// What a run may still spend, and what it has spent: steps, tool calls, tokens, cost and wall time without pauses.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Budget {
    pub caps: RunLimits,
    pub steps: u32,
    pub tool_calls: u32,
    pub tokens: u64,
    pub cost: Decimal,
    /// Milliseconds spent working, pauses left out.
    pub active_ms: i64,
    /// Tokens and cost a tool spent on its own (a delegate's model calls), which the run adds to its totals.
    pub tool_tokens: u64,
    pub tool_cost: Decimal,
    /// Tokens and cost of the calls made beside the step's own, which are not among its `tokens` and `cost` yet.
    pub side_tokens: u64,
    pub side_cost: Decimal,
    /// Tokens and cost set aside for the run's tasks ([`super::tasks`]): not spent by it, and not its to spend.
    pub aside_tokens: u64,
    pub aside_cost: Decimal,
    /// No model call may use more than is left: a worker's run, whose caps are a share of its manager's, and a manager's
    /// while its tasks are open, so all together stay within the manager's caps. Any other run is held to its caps
    /// between its steps.
    pub bounded: bool,
    /// The tool calls an interactive run on a standard model may make before it asks to go on, when it has no tool-call
    /// cap of its own: its step cap, so one limit (the user's turns) bounds both.
    pub turn_tool_calls: Option<u32>,
}

/// The cap a run reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exhausted {
    Steps,
    ToolCalls,
    Tokens,
    Cost,
    Time,
}

impl Exhausted {
    pub fn as_str(self) -> &'static str {
        match self {
            Exhausted::Steps => "steps",
            Exhausted::ToolCalls => "tool calls",
            Exhausted::Tokens => "tokens",
            Exhausted::Cost => "cost",
            Exhausted::Time => "time",
        }
    }
}

impl Budget {
    /// The first cap the run has reached, checked before a step.
    pub fn exhausted(&self) -> Option<Exhausted> {
        let caps = &self.caps;
        if caps.max_steps.is_some_and(|max| self.steps >= max) {
            return Some(Exhausted::Steps);
        }
        if caps.max_tool_calls.is_some_and(|max| self.tool_calls >= max)
            || self.turn_tool_calls.is_some_and(|max| self.tool_calls >= max)
        {
            return Some(Exhausted::ToolCalls);
        }
        if caps
            .max_tokens
            .is_some_and(|max| self.tokens.saturating_add(self.aside_tokens) >= max)
        {
            return Some(Exhausted::Tokens);
        }
        if caps.max_cost.is_some_and(|max| self.cost + self.aside_cost >= max) {
            return Some(Exhausted::Cost);
        }
        if caps
            .max_run_seconds
            .is_some_and(|max| self.active_ms >= i64::try_from(max.saturating_mul(1000)).unwrap_or(i64::MAX))
        {
            return Some(Exhausted::Time);
        }
        None
    }

    /// What the next model call may use at most, when the run is held to what is left ([`Self::bounded`]) and has caps.
    pub fn room(&self) -> Option<crate::provider::Room> {
        let caps = &self.caps;
        let tokens = self.tokens.saturating_add(self.side_tokens);
        let cost = self.cost + self.side_cost + self.aside_cost;
        let room = crate::provider::Room {
            tokens: caps
                .max_tokens
                .map(|max| max.saturating_sub(tokens.saturating_add(self.aside_tokens))),
            cost: caps.max_cost.map(|max| (max - cost).max(Decimal::ZERO)),
        };
        Some(room).filter(|room| self.bounded && *room != crate::provider::Room::default())
    }

    /// Whether the run would not be at a cap but for what is set aside for its tasks, which comes back as they end.
    pub fn only_aside(&self) -> bool {
        let own = Self {
            aside_tokens: 0,
            aside_cost: Decimal::ZERO,
            ..self.clone()
        };
        self.exhausted().is_some() && own.exhausted().is_none()
    }

    /// Whether one more tool call fits the run's cap.
    pub fn has_tool_call(&self) -> bool {
        self.caps.max_tool_calls.is_none_or(|max| self.tool_calls < max)
    }
}

/// The screen session of a run's conversation ([`crate::screen`]): the `screen` tool opens it through the
/// installed `ScreenSessions` on its first call of a step (or finds the one this node holds) and keeps its id here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScreenHandle {
    pub conversation_id: String,
    /// Empty until the session is opened or found.
    pub session_id: String,
    /// The columns and rows a new session draws, the model's `screen-size`; `None` is the default 100x30.
    pub size: Option<(u16, u16)>,
}

impl ScreenHandle {
    pub fn new(conversation_id: &str) -> Self {
        Self {
            conversation_id: conversation_id.to_string(),
            session_id: String::new(),
            size: None,
        }
    }

    #[must_use]
    pub fn sized(mut self, size: Option<(u16, u16)>) -> Self {
        self.size = size;
        self
    }
}

/// The tool call being made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCallRef {
    pub tool_call_id: String,
    pub provider_call_id: String,
    pub name: String,
    pub classification: Classification,
}

/// How the writes of this call are approved ([`crate::approval`]): the approval mode of its policy rule, whether
/// someone can be asked, what the policy says of a write of this tool (a READ tool such as `screen` writes only through
/// an approval, judged as a WRITE), and how long an approval waits.
pub struct Approvals<'a> {
    pub mode: ApprovalMode,
    /// Someone can be asked: the surface has an inline or linked approval.
    pub can_ask: bool,
    /// The policy's rule for a WRITE of this tool: an approval is asked only when it is offered.
    pub write_rule: ToolRule,
    /// Minutes an approval waits for its decision (the conf's `approval-ttl-minutes`).
    pub ttl_minutes: u32,
    /// The user turned this call's tool off for agents in Assist settings: an approved write of it never begins
    /// ([`crate::approval::begin`] fails the approval), whatever the approval said when its call resumed.
    pub turned_off: bool,
    /// The exposure that approves this MCP call by policy: its `mcpApprovalModeEnumId` is policy.
    pub mcp_policy: Option<String>,
    /// The mode the run works in: in Plan a write is refused ([`crate::approval::mode`]).
    pub run_mode: crate::approval::mode::Mode,
    /// A write of this call was refused for Plan.
    pub plan_refused: bool,
    /// Auto-approve let a write of this call through, so its result does not say that the user did.
    pub by_auto: bool,
    /// The tool of the catalog this call runs, when it is `run_tool`'s: what Auto-approve's rules go by.
    pub inner_tool: Option<String>,
    _run: PhantomData<&'a ()>,
}

impl Approvals<'_> {
    pub fn new(mode: ApprovalMode, can_ask: bool) -> Self {
        Self {
            mode,
            can_ask,
            write_rule: ToolRule {
                mode,
                ..ToolRule::default()
            },
            ttl_minutes: 30,
            turned_off: false,
            mcp_policy: None,
            run_mode: crate::approval::mode::Mode::default(),
            plan_refused: false,
            by_auto: false,
            inner_tool: None,
            _run: PhantomData,
        }
    }

    #[must_use]
    pub fn with_run_mode(mut self, mode: crate::approval::mode::Mode) -> Self {
        self.run_mode = mode;
        self
    }

    #[must_use]
    pub fn with_turned_off(mut self, turned_off: bool) -> Self {
        self.turned_off = turned_off;
        self
    }

    #[must_use]
    pub fn with_write_rule(mut self, rule: ToolRule) -> Self {
        self.write_rule = rule;
        self
    }

    #[must_use]
    pub fn with_ttl_minutes(mut self, minutes: u32) -> Self {
        self.ttl_minutes = minutes.max(1);
        self
    }
}

/// How large a result may be, and where one over the model's cap goes ([`crate::tools::spill`]): the run stores it
/// at `dbresource://agent/<runId>/<toolCallId>` after the tool returns and the model gets a preview.
pub struct Spill<'a> {
    pub result_cap: usize,
    /// The rows a list read answers when the call does not say (the model's `list-limit`); 0 is the tool's default.
    pub list_limit: usize,
    pub run_id: Option<&'a str>,
    pub tool_call_id: &'a str,
}

impl Spill<'_> {
    /// `text` within the result cap, cut with a note: what a result comes to when it cannot be stored. Untrusted text in
    /// it stays marked to its end ([`crate::marks`]).
    pub fn fit(&self, text: &str) -> String {
        let count = text.chars().count();
        if count <= self.result_cap || self.result_cap == 0 {
            return text.to_string();
        }
        let marked = crate::marks::Marked::of(text);
        let kept = marked.within(self.result_cap, |room| marked.text.chars().take(room).collect());
        format!("{kept}\n…(cut at {} of {count} characters)", self.result_cap)
    }

    /// `text` within the result cap: as it is when it fits, else a preview in its place and the artifact that holds
    /// it whole, which the run writes with the result under its lease ([`crate::tools::spill::Artifact`]). A run
    /// with no id (a direct MCP call) cuts the text instead.
    pub fn finish(&self, text: &str) -> (String, Option<crate::tools::spill::Artifact>) {
        if self.result_cap == 0 || text.chars().count() <= self.result_cap {
            return (text.to_string(), None);
        }
        let Some(run_id) = self.run_id else {
            return (self.fit(text), None);
        };
        let artifact = crate::tools::spill::Artifact::new(run_id, self.tool_call_id, text);
        let preview = crate::tools::spill::preview(
            text,
            self.result_cap,
            &crate::tools::spill::artifact_id(self.tool_call_id),
        );
        (preview, Some(artifact))
    }
}

/// Everything a tool call is given.
pub struct TurnContext<'a> {
    /// `None` for a direct MCP `tools/call`.
    pub run: Option<&'a RunRef>,
    pub user: &'a UserRef,
    pub agent: &'a AgentDef,
    pub surface: Surface,
    pub caps: &'a ClientCaps,
    pub budget: &'a mut Budget,
    pub cancel: &'a CancelToken,
    pub events: &'a mut EventSink,
    pub screen: Option<&'a mut ScreenHandle>,
    pub approvals: Approvals<'a>,
    pub spill: Spill<'a>,
    pub call: &'a ToolCallRef,
}
