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

//! Runs (plan 4.4): one user request carried to an end, across pauses, as a durable server job.
//!
//! [`start_run`] stores the run (Submitted), its user message, and takes the conversation's one active run with a
//! conditional update of `AgentConversation.activeRunId`; a message sent while a run is active becomes an `AgentInput`
//! the run folds in at its next step (steering). The run is a chain of step jobs on the agent pool ([`pool`]), each in
//! a fresh execution context logged in as the user ([`step`]): one model call and its tool calls, with no transaction
//! open across the call. The node working a run holds its lease ([`lease`]), renewed every 15 seconds with the
//! `cancelRequested` flag read back, and a recovery sweep takes over a run whose lease expired. A tool that waits for
//! someone pauses the run (InputRequired or AuthRequired): it gives up its worker and its lease, and the input that
//! arrives ([`submit_input`]) resumes it. [`cancel_run`] asks it to stop; the partial answer is kept.
//!
//! Every change is an event ([`events`]): stored ones in `AgentRunEvent`, live ones in the node's hub ([`hub`]), and
//! the low-rate signals on the `AgentRun` notification topic. [`state`] is the state table.

pub(crate) mod answers;
pub mod context;
pub mod conversation_note;
pub mod events;
pub mod external;
pub mod hub;
pub mod lease;
pub(crate) mod mode_note;
pub(crate) mod model;
pub mod narrow;
pub mod observe;
pub mod pool;
pub mod screen_note;
pub mod spend;
pub mod state;
pub mod step;
pub mod stream;
pub(crate) mod tasks;
pub mod waits;
pub(crate) mod wall;
pub(crate) mod workers;

pub use workers::{managed_by, Managed};

#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use test_support::grant_agent_use;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use rust_decimal::Decimal;
use serde_json::{json, Value as Json};

use crate::conf::Tier;
use crate::prompt::Surface;
use crate::provider::CancelToken;
use crate::tools::{ClientCaps, Pause, PauseKind};
use crate::{decimal_of, flag_of, int_of, text_of};
use moqui_core::context::{Authz, ExecutionContext, ExecutionContextFactory, Tarpit};
use moqui_core::entity::{is_transaction_conflict, EntityFacade, EntityValue};
use moqui_core::transaction::TransactionAttribute;

pub use context::{AgentDef, Budget, RunLimits, TurnContext};
pub use events::{EventSink, StoredEvent};
pub use hub::RunHub;
pub use state::RunState;

pub(crate) const CONVERSATION: &str = "moqui.agent.AgentConversation";
pub(crate) const RUN: &str = events::RUN;
pub(crate) const MESSAGE: &str = "moqui.agent.AgentMessage";
pub(crate) const PART: &str = "moqui.agent.AgentMessagePart";
pub(crate) const INPUT: &str = "moqui.agent.AgentInput";
pub(crate) const TOOL_CALL: &str = "moqui.agent.AgentToolCall";
pub(crate) const QUESTION: &str = "moqui.agent.AgentQuestion";

/// A run is taken over at most this many times in all (its first attempt included).
pub const MAX_ATTEMPTS: i64 = 3;

/// A run this node works: its cancel token, whether a step job of it runs now, whether another node took its lease
/// (a lost run writes nothing more and leaves its state alone), and the lease generation this node holds it at
/// ([`lease::claim_generation`]; [`NO_GENERATION`] until a claim sets it).
pub(crate) struct LocalRun {
    documents: crate::tools::documents::Recent,
    pub(crate) cancel: CancelToken,
    pub(crate) busy: AtomicBool,
    pub(crate) lost: AtomicBool,
    generation: AtomicI64,
}

/// The generation of a local run no claim has set yet.
const NO_GENERATION: i64 = -1;

impl Default for LocalRun {
    fn default() -> Self {
        Self::at(NO_GENERATION)
    }
}

impl LocalRun {
    fn at(generation: i64) -> Self {
        Self {
            documents: Default::default(),
            cancel: CancelToken::default(),
            busy: AtomicBool::new(false),
            lost: AtomicBool::new(false),
            generation: AtomicI64::new(generation),
        }
    }

    pub(crate) fn is_lost(&self) -> bool {
        self.lost.load(Ordering::SeqCst)
    }

    /// The lease generation this node holds the run at, once a claim set it.
    pub(crate) fn generation(&self) -> Option<i64> {
        Some(self.generation.load(Ordering::SeqCst)).filter(|generation| *generation != NO_GENERATION)
    }

    pub(crate) fn set_generation(&self, generation: i64) {
        self.generation.store(generation, Ordering::SeqCst);
    }

    /// Stop the step working this state: it lost the run, to another node or to a newer claim of this one.
    pub(crate) fn mark_lost(&self) {
        self.lost.store(true, Ordering::SeqCst);
        self.cancel.cancel();
    }
}

/// Who writes a run: this node, and the lease generation its claim got (plans/archive/High-Level-Review.md HL-042). Every
/// write of the engine checks both against the run's row ([`held`]), so a step of an older holding, on this node or
/// another, writes nothing once the run was claimed again. A holder with no generation (code that claimed nothing: a
/// decision, a cancel, the writes after a step gave the lease up) is checked by the owner alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    node: String,
    generation: Option<i64>,
}

impl Holder {
    /// `node`, checked by the owner alone.
    pub fn node_only(node: &str) -> Self {
        Self {
            node: node.to_string(),
            generation: None,
        }
    }

    /// `node` at the lease generation its claim got.
    pub fn at(node: &str, generation: i64) -> Self {
        Self {
            node: node.to_string(),
            generation: Some(generation),
        }
    }

    pub fn node(&self) -> &str {
        &self.node
    }

    pub fn generation(&self) -> Option<i64> {
        self.generation
    }

    pub(crate) fn set_generation(&mut self, generation: Option<i64>) {
        self.generation = generation;
    }
}

/// The factory's run engine: this node's id (the lease owner), the agent pool, the runs it works and the live hub.
pub struct Engine {
    node: String,
    pool: pool::AgentPool,
    local: Mutex<HashMap<String, Arc<LocalRun>>>,
    hub: Arc<RunHub>,
    started: AtomicBool,
    parallel_reads: usize,
    waits: waits::Waits,
    watch_nudges: crate::agent_watch::keeper::Nudges,
}

impl Engine {
    /// The lease owner this node writes: the cluster instance id, else `host:pid`.
    pub fn node(&self) -> &str {
        &self.node
    }

    pub(crate) fn waits(&self) -> &waits::Waits {
        &self.waits
    }

    pub(crate) fn watch_nudges(&self) -> &crate::agent_watch::keeper::Nudges {
        &self.watch_nudges
    }

    pub fn hub(&self) -> Arc<RunHub> {
        Arc::clone(&self.hub)
    }

    /// How many independent reads of a step run at once: up to 4, fewer when the connections the request, service
    /// and agent workers leave do not stretch that far (1 on the default Postgres pool).
    pub fn parallel_reads(&self) -> usize {
        self.parallel_reads
    }

    /// The run's local state; one whose lease was lost is replaced, since this node holds the lease again.
    pub(crate) fn local(&self, run_id: &str) -> Arc<LocalRun> {
        let mut local = lock(&self.local);
        let entry = local.entry(run_id.to_string()).or_default();
        if entry.is_lost() {
            *entry = Arc::default();
        }
        Arc::clone(entry)
    }

    /// The run's local state after this node claimed it at `generation` (a resume, a takeover): a state of an older
    /// holding is marked lost, so a step of it still running stops, and replaced, so that step does not refuse the
    /// next step job as busy.
    pub(crate) fn claimed(&self, run_id: &str, generation: i64) -> Arc<LocalRun> {
        let mut local = lock(&self.local);
        let entry = local.entry(run_id.to_string()).or_default();
        let stale = entry.is_lost() || entry.generation().is_some_and(|known| known != generation);
        if stale {
            entry.mark_lost();
            *entry = Arc::new(LocalRun::at(generation));
        } else {
            entry.set_generation(generation);
        }
        Arc::clone(entry)
    }

    /// Forget the run only when its local state is still `which`.
    pub(crate) fn forget_if(&self, run_id: &str, which: &Arc<LocalRun>) {
        let mut local = lock(&self.local);
        if local.get(run_id).is_some_and(|known| Arc::ptr_eq(known, which)) {
            local.remove(run_id);
        }
    }

    pub(crate) fn local_if(&self, run_id: &str) -> Option<Arc<LocalRun>> {
        lock(&self.local).get(run_id).cloned()
    }

    pub(crate) fn forget(&self, run_id: &str) {
        lock(&self.local).remove(run_id);
    }

    /// The runs this node works now.
    pub fn local_ids(&self) -> Vec<String> {
        lock(&self.local).keys().cloned().collect()
    }

    /// Whether this node works the run now (holds its lease).
    pub fn is_local(&self, run_id: &str) -> bool {
        lock(&self.local).contains_key(run_id)
    }
}

/// The factory's engine, made on first use with its pool (`limits` `max-concurrent-runs`, 8, and `run-queue`, 64).
pub fn engine(factory: &ExecutionContextFactory) -> Arc<Engine> {
    factory.extension(|factory| {
        let limits = crate::facade(factory).conf().limits.clone();
        let node = moqui_core::cluster::instance_id(factory).unwrap_or_else(|| {
            let host = std::env::var("HOSTNAME").unwrap_or_else(|_| "localhost".to_string());
            format!("{host}:{}", std::process::id())
        });
        let pool = pool::AgentPool::start(&limits, moqui_core::service::agent_room(factory));
        let spare = moqui_core::service::spare_connections(factory);
        // a parallel read holds a connection of its own: each worker gets an even share of what the workers leave
        let parallel_reads = spare.map_or(step::PARALLEL_READS, |spare| {
            let workers = pool.workers().max(1);
            let left = usize::try_from(spare).unwrap_or(0).saturating_sub(workers);
            (1 + left / workers).clamp(1, step::PARALLEL_READS)
        });
        Engine {
            node,
            pool,
            parallel_reads,
            local: Mutex::new(HashMap::new()),
            hub: Arc::new(RunHub::new()),
            started: AtomicBool::new(false),
            waits: waits::Waits::default(),
            watch_nudges: crate::agent_watch::keeper::Nudges::default(),
        }
    })
}

/// Start the engine's background work on a booted server: the lease keeper, the recovery sweep on the scheduler's
/// tick, and one sweep now. A second call does nothing.
pub fn start(factory: &Arc<ExecutionContextFactory>) {
    let engine = engine(factory);
    if engine.started.swap(true, Ordering::SeqCst) {
        return;
    }
    lease::report_bindings(factory);
    lease::start_keeper(factory);
    factory
        .service_pools()
        .add_workflow_recovery("assist", lease::sweep_logged);
    lease::sweep_logged(factory);
}

pub(crate) fn now_millis() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

pub(crate) fn stamp(millis: i64) -> Value {
    moqui_core::user::stamp_value(millis)
}

/// The entity facade of the factory.
pub(crate) fn facade_of(factory: &ExecutionContextFactory) -> Result<EntityFacade, Error> {
    factory
        .entity()
        .ok_or_else(|| Error::new("the entity facade is not installed"))
}

/// Run `body` with authorization off: the engine's own bookkeeping on the `moqui.agent` entities, whose owner checks
/// are the engine's.
pub(crate) fn quietly<T>(body: impl FnOnce() -> T) -> T {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    body()
}

/// `body` in a transaction of its own, or the one in place.
/// Whether this is the first time this process refuses Vue SFC to `agent_id` (its error is logged once).
fn first_refusal(agent_id: &str) -> bool {
    static REFUSED: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);
    let mut guard = REFUSED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.get_or_insert_with(Default::default).insert(agent_id.to_string())
}

pub(crate) fn in_tx<T>(facade: &EntityFacade, body: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    facade
        .transactions_for(RUN)?
        .run(TransactionAttribute::UseOrBegin, None, body)
}

/// [`in_tx`] holding its writes for the commit, in one batch (plans/archive/TX-Cache.md, second set 4): the bookkeeping of a
/// step and of each tool call (the run's lease checked under a lock, a step, calls, a message and its parts, the run's
/// counts), which a run makes on every model reply and tool result.
pub(crate) fn in_cache_tx<T>(facade: &EntityFacade, body: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    facade
        .transactions_for(RUN)?
        .run(TransactionAttribute::Cache, None, body)
}

/// A run's row as the engine reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct RunRow {
    pub run_id: String,
    pub conversation_id: String,
    pub agent_id: String,
    pub user_id: String,
    pub run_as_user_id: Option<String>,
    /// The user whose Assist settings narrow this run whatever its surface: it was started from a narrowed session
    /// ([`narrow`]).
    pub narrow_user_id: Option<String>,
    /// The scope of the narrow credential the session it was started from signed in with, and of those its later input
    /// came under, separated by commas ([`narrow`]).
    pub narrow_scope: Option<String>,
    pub surface: Surface,
    pub caps: ClientCaps,
    pub state: RunState,
    pub pause_kind: Option<PauseKind>,
    pub pause_ref: Option<String>,
    pub lease_owner: Option<String>,
    pub lease_expire: Option<i64>,
    pub attempt: i64,
    pub cancel_requested: bool,
    pub step_count: u32,
    pub tool_call_count: u32,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost: Decimal,
    pub limits: RunLimits,
    pub active_seconds: i64,
    /// The tier the client chose; the agent's own tier wins.
    pub tier: Option<Tier>,
    /// The model a call of this run would have gone to, where another answered in its place.
    pub fell_back_from: Option<String>,
    /// The Constitution the run uses, resolved when it started ([`crate::constitution::snapshot`]).
    pub constitution: Option<crate::constitution::snapshot::RunConstitution>,
    /// The `AgentTrigger` that started the run, whose service user is checked by the trigger.
    pub trigger_id: Option<String>,
    /// The run that called this one as a worker.
    pub parent_run_id: Option<String>,
    /// The mode it started with; it works in its conversation's as it is now ([`crate::approval::mode::of_run`]).
    pub mode: crate::approval::mode::Mode,
    /// A change its agent watches for began it, and no user ([`crate::agent_watch::wake`]).
    pub woken: bool,
}

impl RunRow {
    pub fn of(row: &EntityValue) -> Self {
        let count = |field: &str| int_of(row, field).and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
        let tokens = |field: &str| int_of(row, field).and_then(|n| u64::try_from(n).ok()).unwrap_or(0);
        let positive_u32 = |field: &str| {
            int_of(row, field)
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
        };
        Self {
            run_id: text_of(row, "agentRunId").unwrap_or_default(),
            woken: text_of(row, "clientRequestId").is_some_and(|id| id.starts_with(crate::agent_watch::wake::WOKEN)),
            conversation_id: text_of(row, "conversationId").unwrap_or_default(),
            agent_id: text_of(row, "agentId").unwrap_or_default(),
            user_id: text_of(row, "userId").unwrap_or_default(),
            run_as_user_id: text_of(row, "runAsUserId"),
            narrow_user_id: text_of(row, "narrowUserId"),
            narrow_scope: text_of(row, "narrowScope"),
            surface: text_of(row, "surfaceEnumId")
                .and_then(|surface| Surface::parse(&surface))
                .unwrap_or_default(),
            caps: ClientCaps::from_text(&text_of(row, "capsText").unwrap_or_default()),
            state: text_of(row, "statusId")
                .and_then(|status| RunState::from_status_id(&status))
                .unwrap_or(RunState::Submitted),
            pause_kind: text_of(row, "pauseKindEnumId").and_then(|kind| PauseKind::from_enum_id(&kind)),
            pause_ref: text_of(row, "pauseRef"),
            lease_owner: text_of(row, "leaseOwner"),
            lease_expire: row.get("leaseExpireDate").and_then(crate::millis_of),
            attempt: int_of(row, "attempt").unwrap_or(0),
            cancel_requested: flag_of(row, "cancelRequested") == Some(true),
            step_count: count("stepCount"),
            tool_call_count: count("toolCallCount"),
            input_tokens: tokens("inputTokens"),
            output_tokens: tokens("outputTokens"),
            cost: decimal_of(row, "cost").unwrap_or_default(),
            limits: RunLimits {
                max_steps: positive_u32("maxSteps"),
                max_tool_calls: positive_u32("maxToolCalls"),
                max_tokens: int_of(row, "maxTokens")
                    .and_then(|n| u64::try_from(n).ok())
                    .filter(|n| *n > 0),
                max_cost: decimal_of(row, "maxCost").filter(|cost| *cost > Decimal::ZERO),
                max_run_seconds: int_of(row, "maxRunSeconds")
                    .and_then(|n| u64::try_from(n).ok())
                    .filter(|n| *n > 0),
            },
            active_seconds: int_of(row, "activeSeconds").unwrap_or(0),
            tier: text_of(row, "tier").and_then(|tier| Tier::parse(&tier)),
            fell_back_from: text_of(row, "fellBackFromModelId"),
            constitution: crate::constitution::snapshot::RunConstitution::of_run(row),
            trigger_id: text_of(row, "triggerId"),
            parent_run_id: text_of(row, "parentRunId"),
            mode: crate::approval::mode::Mode::of(row),
        }
    }

    /// The user the tools run as: the run-as user of a job, else the run's user.
    pub fn acting_user(&self) -> &str {
        self.run_as_user_id.as_deref().unwrap_or(&self.user_id)
    }

    /// Whether it is paused for someone, and not for what ends by itself (a command, its user's page).
    pub fn waits_for_user(&self) -> bool {
        self.state.is_paused() && !self.pause_kind.is_some_and(PauseKind::goes_on_alone)
    }
}

/// The run `run_id`.
///
/// # Errors
///
/// Returns an error when the row cannot be read.
pub fn load_run(facade: &EntityFacade, run_id: &str) -> Result<Option<RunRow>, Error> {
    Ok(facade
        .find(RUN)?
        .eq("agentRunId", Value::string(run_id))
        .disable_authz()
        .one()?
        .map(|row| RunRow::of(&row)))
}

/// The run of a conversation that began last.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(crate) fn last_run(facade: &EntityFacade, conversation_id: &str) -> Result<Option<RunRow>, Error> {
    let runs = facade
        .find(RUN)?
        .eq("conversationId", Value::string(conversation_id))
        .order_by("submittedDate", true)
        .limit(1)
        .disable_authz()
        .list()?;
    Ok(runs.values().first().map(RunRow::of))
}

/// The run's user, for an owner check; `None` when there is no such run.
///
/// # Errors
///
/// Returns an error when the row cannot be read.
pub fn run_owner(facade: &EntityFacade, run_id: &str) -> Result<Option<String>, Error> {
    Ok(load_run(facade, run_id)?.map(|run| run.user_id))
}

/// What a new run is.
#[derive(Clone, Debug, Default)]
pub struct StartRequest {
    pub user_id: String,
    /// `assist` when empty.
    pub agent_id: String,
    /// A new conversation when `None`.
    pub conversation_id: Option<String>,
    pub surface: Surface,
    pub text: String,
    /// The volatile `<context>` block of this message ([`crate::prompt::build_tail`]).
    pub tail: Option<String>,
    /// The page it was sent from, whose tools the agent is told of ([`screen_note`]).
    pub page: Option<crate::tools::screen_tool::ScreenBinding>,
    /// The caller's id of the request: the same request again gets the same run.
    pub client_request_id: Option<String>,
    pub client_message_id: Option<String>,
    /// What the client can do, which lowers the surface's capabilities; `None` keeps them all.
    pub client_caps: Option<Vec<String>>,
    /// Capabilities an internal caller adds (a test's tools, a surface adapter); never from a client.
    pub extra_caps: Vec<String>,
    /// Caps the caller asks for, which only lower the agent's.
    pub limits: RunLimits,
    /// The tools run as the agent's `runAsUserId` instead of the user: for internal callers only (a trigger or a
    /// scheduled job), never from a service a user calls.
    pub run_as_agent_user: bool,
    /// An `AgentTrigger` starts it. One that runs as an agent's own account asks nobody whether that account is offered
    /// the agent: an administrator named both. Set by the trigger alone, never from a service's parameter.
    pub by_trigger: bool,
    /// It answers what is there for all, not words its caller gives it: a trigger's record, a message of a chat room. So
    /// a run that keeps to local models and brought it about does not hold it to them ([`model::started_local`]). Set by
    /// the adapter that read those itself, never from a service's parameter.
    pub answers_all: bool,
    /// Its words are of a conversation that keeps to local models, so this one does from now on.
    pub keep_local: bool,
    /// The tier the client chose (the drawer's Fast, Balanced, Thorough); an agent that names its own keeps it, and a
    /// message queued to an active run leaves that run's as it is.
    pub tier: Option<Tier>,
    /// The screen state of a new conversation (the drawer's page when it sent the first message), so its first screen
    /// session opens where the user is.
    pub screen_state: Option<crate::screen::ScreenState>,
    /// The new run is made but not handed to the agent pool: the caller does what must come first (the drawer's
    /// follow claim and page sync, only once the run is there) and then calls [`submit_started`].
    pub defer_submit: bool,
    /// Files the user attached to the message (the drawer's `attachments`): each the data of a `file` part,
    /// `{attachmentId, ref, fileName, mediaType, size, location}`, checked by the caller as the user's.
    pub attachments: Vec<Json>,
    /// The manager run of a worker's run ([`workers`]): the new run and its conversation name it, the run is narrowed as
    /// the manager is, and the agent need not serve the surface, which is the manager's.
    pub parent_run_id: Option<String>,
    /// The task a worker's run is for, recorded in the transaction that makes the run.
    pub task: Option<tasks::TaskStart>,
    /// The mode the user chose with this message, which becomes the conversation's; `None` leaves it as it is (Manual for
    /// a new one). The caller has checked it ([`crate::approval::mode::choosable`]).
    pub mode: Option<crate::approval::mode::Mode>,
    /// The mode the client that sends the message shows for its conversation: the start is refused when the conversation
    /// is in another now, unless the message brings a `mode` of its own. `None` is not checked.
    pub shown_mode: Option<crate::approval::mode::Mode>,
    /// A new conversation starts private ([`crate::private`]).
    pub private: Option<crate::private::Start>,
    /// The user wrote `text` themselves, in a client's composer ([`crate::approval::auto::shown::said`]): what
    /// Auto-approve takes for their words. `None` for any other message (a canvas button's, a worker's task).
    pub said: Option<Json>,
    /// A change started it and no user ([`crate::agent_watch::wake`]): `text` is what the agent is told of the change, kept as
    /// a note and not as a user's message. Nothing is started where the conversation has a run at work.
    pub woken: Option<crate::agent_watch::wake::Woken>,
}

/// The metadata of a user message: the `<context>` it was sent with, the page it was sent from, and the mark that its user
/// wrote it.
fn message_metadata(tail: Option<&str>, page: Option<&Json>, said: Option<&Json>) -> Option<Json> {
    let mut metadata = serde_json::Map::new();
    if let Some(tail) = tail.filter(|tail| !tail.is_empty()) {
        metadata.insert("tail".to_string(), json!(tail));
    }
    if let Some(page) = page {
        metadata.insert(screen_note::PAGE.to_string(), page.clone());
    }
    if let Some(said) = said {
        metadata.insert(crate::approval::auto::shown::SAID.to_string(), said.clone());
    }
    (!metadata.is_empty()).then_some(Json::Object(metadata))
}

/// What [`start_run`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Started {
    pub run_id: String,
    pub conversation_id: String,
    pub state: RunState,
    /// A run was active, so the message went to it as input.
    pub queued: bool,
    /// The client request id named a run that exists, which is returned as it is.
    pub existing: bool,
}

/// Whether a run is only for a user its agent is offered to. Not a presenter's request: it runs as whoever asked in the
/// call, and the profile's permission says who may pick it for the call. Not a worker's run: its manager's agent names
/// it. Not a trigger's as an agent's own account (`service_user`).
pub(crate) fn offer_asked(surface: Surface, parent_run_id: Option<&str>, service_user: impl FnOnce() -> bool) -> bool {
    surface != Surface::Presenter && parent_run_id.is_none() && !service_user()
}

/// Start a run of `request.agent_id` for `request.user_id`, or hand the message to the conversation's active run.
/// The caller has checked that the user may use agents (`AgentUse`); here the agent must exist, not be disabled, be
/// offered to the user where that is asked ([`offer_asked`], [`AgentDef::offered_to`]) and serve the surface, the
/// models must not be refused to the user, and the conversation must be the user's. A user over their daily quota gets
/// a Rejected run.
///
/// # Errors
///
/// Returns an error when the agent, the user or the conversation is not found or not allowed, or the rows cannot be
/// written.
pub fn start_run(factory: &Arc<ExecutionContextFactory>, request: &StartRequest) -> Result<Started, Error> {
    let facade = facade_of(factory)?;
    let engine = engine(factory);
    let llm = crate::facade(factory);
    if !llm.enabled() {
        return Err(crate::refused(
            moqui_core::context::ErrorKind::BadRequest,
            "the llm-facade is disabled",
        ));
    }
    let agent_id = if request.agent_id.is_empty() {
        "assist"
    } else {
        request.agent_id.as_str()
    };
    // the Constitution of a new run (plans/archive/LLM-A2A-Assist.md 7.10): resolved now, kept for the run's whole life
    let constitution_user = if request.run_as_agent_user {
        AgentDef::load(&facade, agent_id)
            .ok()
            .flatten()
            .and_then(|agent| agent.run_as_user_id)
    } else {
        None
    }
    .unwrap_or_else(|| request.user_id.clone());
    let (constitution, _) = crate::constitution::snapshot::pick(
        factory,
        &facade,
        crate::constitution::snapshot::scope_for(request.surface, request.run_as_agent_user, &request.user_id),
        &constitution_user,
    );
    let started = quietly(|| -> Result<Started, Error> {
        // before anything else is said of the agent: one the user is not offered is as one that is not there
        let agent = AgentDef::load(&facade, agent_id)?
            .filter(|agent| !agent.disabled)
            .filter(|agent| {
                let service_user = || request.by_trigger && step::agent_account(&facade, &request.user_id);
                !offer_asked(request.surface, request.parent_run_id.as_deref(), service_user)
                    || agent.offered_to(&request.user_id)
            })
            .ok_or_else(|| {
                crate::refused(
                    moqui_core::context::ErrorKind::NotFound,
                    format!("there is no agent {agent_id}"),
                )
            })?;
        if request.parent_run_id.is_none() && !agent.serves(request.surface) {
            return Err(crate::refused(
                moqui_core::context::ErrorKind::BadRequest,
                format!(
                    "agent {agent_id} does not serve the {} surface",
                    request.surface.as_str()
                ),
            ));
        }
        if request.user_id.is_empty() {
            return Err(crate::refused(
                moqui_core::context::ErrorKind::AuthenticationRequired,
                "a run needs a user",
            ));
        }
        // an external user or a guarded account runs no agent, whatever the caller checked
        if moqui_core::user::models_refused(&request.user_id, moqui_core::user::ModelUse::Agent) {
            return Err(crate::refused(
                moqui_core::context::ErrorKind::Unauthorized,
                "the agents are not available to this user",
            ));
        }
        if let Some(existing) = existing_message(&facade, &request.user_id, request.client_message_id.as_deref())? {
            return Ok(existing);
        }
        if let Some(client_request_id) = &request.client_request_id {
            if let Some(row) = facade
                .find(RUN)?
                .eq("userId", Value::string(&request.user_id))
                .eq("clientRequestId", Value::string(client_request_id))
                .disable_authz()
                .one()?
            {
                let run = RunRow::of(&row);
                return Ok(Started {
                    run_id: run.run_id,
                    conversation_id: run.conversation_id,
                    state: run.state,
                    queued: false,
                    existing: true,
                });
            }
        }
        let mut caps = ClientCaps::for_surface(request.surface);
        if let Some(client) = &request.client_caps {
            caps = caps.lowered(client.iter().map(String::as_str));
        }
        // the screen tools need the host's screen sessions; a client may lower this as any other
        let screen_cap = crate::tools::caps::SCREEN;
        if request.surface != Surface::Code
            && crate::screen::installed()
            && request
                .client_caps
                .as_ref()
                .is_none_or(|client| client.iter().any(|cap| cap == screen_cap))
        {
            caps = caps.with([screen_cap]);
        }
        // the development tools, and on the drawer the screen-xml dialect, for a dev-aide user on a dev instance, to an
        // agent whose tool policy pins one of them (the dev agent; another an admin opts in)
        let dev_agent = || {
            quietly(|| crate::tools::ToolPolicy::load(&facade, &agent.agent_id))
                .map(|policy| policy.dev_agent())
                .unwrap_or(false)
        };
        if request.surface != Surface::Code
            && moqui_core::devtools::dev_aide_user(factory, &request.user_id)
            && dev_agent()
        {
            caps = caps.with([crate::tools::caps::DEV]);
            if caps.has(crate::tools::caps::UI_OPENUI) {
                caps = caps.with([crate::tools::caps::UI_SCREEN_XML, crate::tools::caps::UI_QVUE_SCREEN]);
            }
        }
        // an agent with Plan may present a plan to a user who sits at it, whatever the mode now; a worker's run may not,
        // its manager does
        if crate::approval::mode::offered(&agent).contains(&crate::approval::mode::Mode::Plan)
            && request.parent_run_id.is_none()
            && matches!(request.surface, Surface::Drawer | Surface::Tui)
        {
            caps = caps.with([crate::tools::caps::PLAN]);
        }
        // an agent that names workers may give them tasks, unless it is one itself, by its run or its conversation
        if !agent.allowed_workers.is_empty()
            && request.parent_run_id.is_none()
            && !matches!(request.surface, Surface::Mcp | Surface::Code)
        {
            let a_workers = match &request.conversation_id {
                Some(id) => model::manager_of(&facade, id)?.is_some(),
                None => false,
            };
            if !a_workers {
                caps = caps.with([crate::tools::caps::WORKERS]);
            }
        }
        // the canvas dialects the agent does not write are off whatever the surface offers (Vue SFC is off by default);
        // Vue SFC is off too for an agent that reads content other people wrote, whatever seed data or a later remote
        // row made it (AS27), with an error naming it once, and in a turn that someone's change began
        let vue_sfc_refused = agent.allows_dialect("vue-sfc")
            && agent.row.as_ref().is_some_and(|row| {
                let sources = quietly(|| crate::agent_admin::untrusted_sources(&facade, row)).unwrap_or_default();
                if !sources.is_empty() && first_refusal(&agent.agent_id) {
                    tracing::error!(
                    agent = agent.agent_id.as_str(),
                    "agent {} names vue-sfc but reads content other people wrote ({}): its Vue SFC canvases are off",
                    agent.agent_id,
                    sources.join("; ")
                );
                }
                !sources.is_empty()
            });
        let vue_sfc_refused = vue_sfc_refused || request.woken.is_some();
        let caps =
            caps.dialects_only(|dialect| agent.allows_dialect(dialect) && !(vue_sfc_refused && dialect == "vue-sfc"));
        let caps = caps.with(request.extra_caps.iter().map(String::as_str));
        // the user's Turns allowed on their own surfaces, the drawer and the terminal
        let user_steps = caps
            .interactive()
            .then(|| crate::turns::user_turns(&request.user_id, &llm.conf().limits))
            .flatten();
        let limits = RunLimits::of(&agent, &llm.conf().limits, &request.limits, user_steps);
        let quota = crate::usage::check_quota(&facade, &llm.conf().limits, &request.user_id, "agent", now_millis())?;
        // an @name of a skill loads it after the message (plan 7.5), when a user wrote it: a worker's task has its manager's
        // words, and what the server adds to them (a change)
        let mentions = (request.task.is_none() && request.text.contains('@')).then(|| {
            crate::skills::SkillIndex::for_audience(
                factory,
                &facade,
                &crate::skills::Audience {
                    user_id: Some(&request.user_id),
                    agent_id: Some(&agent.agent_id),
                    surface: Some(request.surface),
                },
            )
        });
        // under the mark of a command over a mesh, the conversation's active run is marked before the message is
        // queued to it, so no step of it reads the message unmarked (plans/archive/Chat-Mesh.md §4.6)
        let mesh_mark = ExecutionContext::with_current(ExecutionContext::mesh_origin).flatten();
        if let (Some(mark), Some(conversation_id)) = (&mesh_mark, &request.conversation_id) {
            let active = quietly(|| {
                facade
                    .find(CONVERSATION)?
                    .eq("conversationId", Value::string(conversation_id))
                    .disable_authz()
                    .one()
            })?
            .and_then(|row| text_of(&row, "activeRunId"));
            if let Some(active) = active {
                quietly(|| moqui_core::service::mesh_admin::mark_run(&facade, &active, mark))?;
            }
        }
        let hold_local = request.keep_local || model::started_local(&llm, &facade, request);
        let private = match (&request.conversation_id, &request.parent_run_id) {
            (None, None) => crate::private::Start::of(&facade, request.private.as_ref())?,
            // a conversation that is there keeps its own mark, and a worker's goes by its manager's
            _ => None,
        };
        // one try, and one more when the active run the conversation names turns out to have ended
        for _ in 0..2 {
            let outcome = in_tx(&facade, || {
                begin_run(
                    &facade,
                    &engine,
                    &agent,
                    request,
                    &caps,
                    &limits,
                    quota.exceeded.as_deref(),
                    lease::lease_millis(factory),
                    mentions.as_ref(),
                    &constitution,
                    &llm.conf().limits,
                    hold_local,
                    private.as_ref(),
                )
            })?;
            match outcome {
                Begun::Started(started) => return Ok(started),
                Begun::Queued {
                    run_id,
                    conversation_id,
                    state,
                } => {
                    // the run the message went to keeps the mark before it is resumed
                    if let Some(mark) = &mesh_mark {
                        quietly(|| moqui_core::service::mesh_admin::mark_run(&facade, &run_id, mark))?;
                    }
                    if state.is_paused() {
                        resume(factory, &facade, &run_id)?;
                    }
                    return Ok(Started {
                        run_id,
                        conversation_id,
                        state,
                        queued: true,
                        existing: false,
                    });
                }
                Begun::Stale => continue,
                Begun::Busy(state) => {
                    return Ok(Started {
                        run_id: String::new(),
                        conversation_id: request.conversation_id.clone().unwrap_or_default(),
                        state,
                        queued: false,
                        existing: true,
                    })
                }
            }
        }
        Err(Error::new("the conversation's active run could not be settled"))
    })?;
    if !started.queued && !started.existing {
        let rejected = started.state == RunState::Rejected;
        let mut sink = EventSink::new(factory, &facade, &started.run_id, &request.user_id);
        let mut payload = json!({"runId": started.run_id, "conversationId": started.conversation_id,
            "state": started.state.wire(), "statusId": started.state.status_id()});
        if rejected {
            payload["errorCode"] = json!("quota_exhausted");
        }
        sink.emit("run.state", payload.clone());
        if rejected {
            sink.emit(
                "run.done",
                json!({"runId": started.run_id, "state": started.state.wire(), "errorCode": "quota_exhausted"}),
            );
        }
        sink.signal(payload);
        quietly(|| sink.flush_logged());
    }
    // a run started, or a message queued to one, under the mark of a command over a mesh keeps the mark for its whole
    // life, its resumes and its child runs included (plans/archive/Chat-Mesh.md §4.6); before it is handed to the pool
    if let Some(mark) = ExecutionContext::with_current(ExecutionContext::mesh_origin).flatten() {
        if !started.existing {
            quietly(|| moqui_core::service::mesh_admin::mark_run(&facade, &started.run_id, &mark))?;
        }
    }
    if !request.defer_submit {
        submit_started(factory, &started)?;
    }
    Ok(started)
}

/// Hand a run [`start_run`] made to the agent pool (once; a queued message, an existing run or a rejected one has
/// nothing to hand). A run that cannot be queued is released for the recovery sweep.
///
/// # Errors
///
/// Returns an error when the lease of a run the pool refused cannot be released.
pub fn submit_started(factory: &Arc<ExecutionContextFactory>, started: &Started) -> Result<(), Error> {
    if started.queued || started.existing || started.state != RunState::Submitted {
        return Ok(());
    }
    let facade = facade_of(factory)?;
    submit_when_committed(factory, &facade, &started.run_id, 1)
}

/// Queue the run's next step on the agent pool once the rows written for it are committed: with a transaction in
/// place on this thread (a service that started the run, a chat agent's run under `deliver#AgentMessage`), after it
/// commits, since a worker that reads the run before then does not see it (or sees it still paused) and stops; else
/// now. A run the pool refuses is released for the recovery sweep.
///
/// # Errors
///
/// Returns an error when the commit hook cannot be registered, or (now) the lease of a refused run cannot be released.
fn submit_when_committed(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    run_id: &str,
    generation: i64,
) -> Result<(), Error> {
    let submit = {
        let factory = Arc::clone(factory);
        let facade = facade.clone();
        let run_id = run_id.to_string();
        move || -> Result<(), Error> {
            // Admit only the handoff here. Assist retains the run lease and its bounded model pool.
            let worker = Arc::clone(&factory);
            let id = run_id.clone();
            if !factory.service_pools().wake_workflow(move || {
                let context = worker.new_context();
                let _entered = context.enter();
                let engine = engine(&worker);
                let local = engine.local(&id);
                if let Err(error) = pool::submit(&worker, &id) {
                    tracing::error!("agent run {id} could not be queued: {error}");
                    engine.forget_if(&id, &local);
                    if let Err(err) = quietly(|| {
                        lease::release_generation(&facade_of(&worker)?, &id, engine.node(), Some(generation))
                    }) {
                        tracing::error!("agent run {id} must await lease expiry: {err}");
                    }
                }
            }) {
                tracing::warn!("workflow capacity full; releasing agent run {run_id} for recovery");
                quietly(|| lease::release_generation(&facade, &run_id, engine(&factory).node(), Some(generation)))?;
            }
            Ok(())
        }
    };
    let tx = facade.transactions_for(RUN)?;
    if !tx.in_transaction() {
        return submit();
    }
    let run_id = run_id.to_string();
    tx.on_commit(move || {
        if let Err(error) = submit() {
            tracing::error!("the lease of agent run {run_id} the pool refused could not be given up: {error}");
        }
    })
}

enum Begun {
    Started(Started),
    Queued {
        run_id: String,
        conversation_id: String,
        state: RunState,
    },
    /// The conversation named an active run that had ended; it was cleared.
    Stale,
    /// A change that was to start it is told to the run at work, or was told.
    Busy(RunState),
}

/// How many runs of `user_id` wait for one of the node's agent workers or hold one, without those of workers.
pub(crate) fn open_runs(facade: &EntityFacade, user_id: &str) -> Result<i64, Error> {
    facade
        .find(RUN)?
        .eq("userId", Value::string(user_id))
        .condition(Condition::is_null("parentRunId"))
        .condition(Condition::is_in(
            "statusId",
            vec![
                Value::string(RunState::Submitted.status_id()),
                Value::string(RunState::Working.status_id()),
            ],
        ))
        .disable_authz()
        .count()
}

#[allow(clippy::too_many_arguments)]
fn begin_run(
    facade: &EntityFacade,
    engine: &Engine,
    agent: &AgentDef,
    request: &StartRequest,
    caps: &ClientCaps,
    limits: &RunLimits,
    over_quota: Option<&str>,
    lease: i64,
    mentions: Option<&crate::skills::SkillIndex>,
    constitution: &crate::constitution::snapshot::RunConstitution,
    most: &crate::conf::LimitsConf,
    hold_local: bool,
    private: Option<&crate::private::Start>,
) -> Result<Begun, Error> {
    let now = now_millis();
    let conversation_id = match &request.conversation_id {
        Some(conversation_id) => {
            let row = facade
                .find(CONVERSATION)?
                .eq("conversationId", Value::string(conversation_id))
                .for_update(true)
                .disable_authz()
                .one()?
                .filter(|row| text_of(row, "userId").as_deref() == Some(request.user_id.as_str()))
                .ok_or_else(|| Error::new(format!("there is no agent conversation {conversation_id}")))?;
            // Neither the drawer nor another adapter can add capabilities to a Code conversation.
            let code = text_of(&row, "surfaceEnumId").as_deref() == Some(Surface::Code.enum_id());
            if code != (request.surface == Surface::Code) {
                return Err(Error::new("use the conversation's own surface"));
            }
            if !crate::conversation::uses_native(&row) {
                return Err(Error::new("use ConversationServices.start#Run for this conversation"));
            }
            if let Some(mode) = request.mode {
                crate::approval::mode::choose(facade, conversation_id, mode)?;
            } else if let Some(told) = request.shown_mode {
                // under the conversation's lock, so no choice of another tab comes between
                if let Some(why) = crate::approval::mode::stale(facade, &row, Some(told))? {
                    return Err(crate::refused(moqui_core::context::ErrorKind::Conflict, why));
                }
            }
            if hold_local {
                model::hold_local(facade, conversation_id)?;
            }
            if let Some(active) = text_of(&row, "activeRunId") {
                let at_work = load_run(facade, &active)?;
                // a question of the worker's is its user's to answer, never its manager's
                if request.task.is_some() && at_work.as_ref().is_some_and(RunRow::waits_for_user) {
                    return Err(crate::refused(
                        moqui_core::context::ErrorKind::Conflict,
                        "it waits for its user, who answers it on its card: send this once it goes on",
                    ));
                }
                // nor is a turn of its user's there the manager's to steer, whose answer it would never read
                if request.task.is_some() && at_work.as_ref().is_some_and(|run| run.parent_run_id.is_none()) {
                    return Err(crate::refused(
                        moqui_core::context::ErrorKind::Conflict,
                        "its user is writing with it now: send this later",
                    ));
                }
                match at_work.map(|run| run.state) {
                    // it is told of the change itself
                    Some(state) if !state.is_terminal() && request.woken.is_some() => {
                        return Ok(Begun::Busy(state));
                    }
                    Some(state) if !state.is_terminal() => {
                        let page = request.page.as_ref().map(|page| json!(page));
                        let mut attached = message_metadata(None, page.as_ref(), request.said.as_ref());
                        if !request.attachments.is_empty() {
                            attached.get_or_insert_with(|| json!({}))["attachments"] = json!(request.attachments);
                        }
                        add_input_with(
                            facade,
                            &active,
                            &request.user_id,
                            "AgikMessage",
                            &request.text,
                            attached.as_ref(),
                            request.tail.as_deref(),
                            request.client_message_id.as_deref(),
                        )?;
                        // a narrowed context drives the run it queued into no wider than one it starts
                        narrow::narrow_by_input(facade, &active, &request.user_id)?;
                        return Ok(Begun::Queued {
                            run_id: active,
                            conversation_id: conversation_id.clone(),
                            state,
                        });
                    }
                    _ => {
                        clear_active(facade, conversation_id, &active)?;
                        return Ok(Begun::Stale);
                    }
                }
            }
            // nothing is written for a change where it cannot start a turn: it waits, and is tried again
            if request.woken.is_some() && over_quota.is_some() {
                return Ok(Begun::Busy(RunState::Rejected));
            }
            conversation_id.clone()
        }
        None => {
            let mut row = facade.make_value(CONVERSATION)?;
            row.set_sequenced_id_primary(facade)?;
            row.set("userId", Value::string(&request.user_id));
            row.set("agentId", Value::string(&agent.agent_id));
            row.set("surfaceEnumId", Value::string(request.surface.enum_id()));
            row.set("statusId", Value::string("AgcActive"));
            row.set("lastMessageSeq", Value::I64(0));
            if let Some(parent) = &request.parent_run_id {
                row.set("parentRunId", Value::string(parent));
            }
            // the Constitution's notes it carries: its agent's domains and its screen's (AS31)
            let domains = crate::constitution::snapshot::conversation_domains(
                facade,
                &agent.constitution_domains,
                request.screen_state.as_ref().map(|state| state.path.as_str()),
            );
            if !domains.is_empty() {
                row.set("constitutionDomains", Value::string(domains.join(",")));
            }
            if hold_local {
                row.set("localOnly", Value::string("Y"));
            }
            if let Some(private) = private {
                private.set_on(&mut row);
            }
            if let Some(mode) = request.mode {
                mode.set_on(&mut row);
            }
            row.set("createdDate", stamp(now));
            if let Some(state) = &request.screen_state {
                if let Ok(text) = serde_json::to_string(state) {
                    row.set("screenStateJson", Value::string(text));
                }
            }
            row.create(facade)?;
            text_of(&row, "conversationId").unwrap_or_default()
        }
    };
    let state = if over_quota.is_some() {
        RunState::Rejected
    } else {
        RunState::Submitted
    };
    let (mut worker_limits, mut task_share) = (limits.clone(), tasks::Share::default());
    if let Some(task) = &request.task {
        if let Some(reason) = over_quota {
            return Err(crate::refused(moqui_core::context::ErrorKind::Tarpit, reason));
        }
        let (held, share) = tasks::admit(facade, request, task, most.run_workers, limits)?;
        (worker_limits, task_share) = (held, share);
    }
    let limits = &worker_limits;
    // a user's runs that wait for or hold one of the node's agent workers: past `limits@user-open-runs` a new one is
    // refused (429), so one user does not fill the pool everyone's steps share (SEC-AI-89); counted under the
    // conversation's transaction, a refusal rolls back what this start wrote. The runs of workers have a limit of their
    // own, for each manager, so a manager beside its workers does not keep its user from another chat
    let allowed = most.user_open_runs;
    if state == RunState::Submitted && allowed > 0 && request.parent_run_id.is_none() {
        let open = open_runs(facade, &request.user_id)?;
        if open >= i64::from(allowed) {
            return Err(moqui_core::context::Error::of_kind(
                moqui_core::context::ErrorKind::Tarpit,
                format!(
                    "you have {open} agent runs waiting or working, the most at once; wait for one to end and try again"
                ),
            )
            .with_retry_after(15)
            .into());
        }
    }
    let mut run = facade.make_value(RUN)?;
    run.set_sequenced_id_primary(facade)?;
    let run_id = text_of(&run, "agentRunId").unwrap_or_default();
    for (field, value) in [
        ("conversationId", Value::string(&conversation_id)),
        ("agentId", Value::string(&agent.agent_id)),
        ("userId", Value::string(&request.user_id)),
        ("surfaceEnumId", Value::string(request.surface.enum_id())),
        ("capsText", Value::string(caps.to_text())),
        ("statusId", Value::string(state.status_id())),
        ("attempt", Value::I64(1)),
        ("cancelRequested", Value::string("N")),
        ("lastEventSeq", Value::I64(0)),
        ("stepCount", Value::I64(0)),
        ("toolCallCount", Value::I64(0)),
        ("submittedDate", stamp(now)),
    ] {
        run.set(field, value);
    }
    constitution.set_on(&mut run);
    // a job's tools run as the agent's run-as user, only when an internal caller asks for it
    if request.run_as_agent_user {
        if let Some(run_as) = &agent.run_as_user_id {
            run.set("runAsUserId", Value::string(run_as));
        }
    }
    if let Some(client_request_id) = &request.client_request_id {
        run.set("clientRequestId", Value::string(client_request_id));
    }
    // a worker's run: its manager named, and narrowed as its manager is
    if let Some(parent) = &request.parent_run_id {
        run.set("parentRunId", Value::string(parent));
        if let Some(manager) = facade
            .find(RUN)?
            .eq("agentRunId", Value::string(parent))
            .disable_authz()
            .one()?
        {
            for field in ["narrowUserId", "narrowScope", "runAsUserId"] {
                if let Some(value) = text_of(&manager, field) {
                    run.set(field, Value::string(value));
                }
            }
        }
    }
    crate::approval::mode::of_run(facade, &RunRow::of(&run))?.set_on(&mut run);
    // started from a narrowed session (a drawer or terminal run's tool, script or trigger): narrowed as it is
    if let Some(user_id) = narrow::started_narrowed(facade, &request.user_id) {
        run.set("narrowUserId", Value::string(user_id));
    }
    // started under a narrow credential (an `ai` app password on A2A, a gateway key): its steps keep its scope
    if let Some(scope) = narrow::started_scope(&request.user_id) {
        let kept = text_of(&run, "narrowScope");
        run.set(
            "narrowScope",
            Value::string(narrow::join_scopes(kept.as_deref(), &scope)),
        );
    }
    // the client's tier, unless the agent names its own
    if let Some(tier) = request.tier.filter(|_| agent.tier.is_none()) {
        run.set("tier", Value::string(tier.as_str()));
    }
    let set_limit = |run: &mut EntityValue, field: &str, value: Option<Value>| {
        if let Some(value) = value {
            run.set(field, value);
        }
    };
    set_limit(&mut run, "maxSteps", limits.max_steps.map(|n| Value::I64(i64::from(n))));
    set_limit(
        &mut run,
        "maxToolCalls",
        limits.max_tool_calls.map(|n| Value::I64(i64::from(n))),
    );
    set_limit(
        &mut run,
        "maxTokens",
        limits.max_tokens.and_then(|n| i64::try_from(n).ok()).map(Value::I64),
    );
    set_limit(&mut run, "maxCost", limits.max_cost.map(Value::Decimal));
    set_limit(
        &mut run,
        "maxRunSeconds",
        limits
            .max_run_seconds
            .and_then(|n| i64::try_from(n).ok())
            .map(Value::I64),
    );
    if let Some(reason) = over_quota {
        run.set("statusReason", Value::string(reason));
        run.set("errorCode", Value::string("quota_exhausted"));
        run.set("endedDate", stamp(now));
    } else {
        run.set("leaseOwner", Value::string(engine.node()));
        run.set(
            "leaseExpireDate",
            stamp(moqui_core::cluster::db_now(facade).saturating_add(lease)),
        );
        run.set("leaseGeneration", Value::I64(1));
    }
    run.create(facade)?;
    if state == RunState::Submitted && !take_active(facade, &conversation_id, &run_id)? {
        // another start took the conversation between the read and now
        run.delete(facade)?;
        return Ok(Begun::Stale);
    }
    if let Some(task) = &request.task {
        tasks::begin(facade, request, task, task_share, &RunRow::of(&run))?;
    }
    // the AT_LLM tarpit counts a run where it is made, under the conversation's lock: never a message handed to the
    // active run, a step, a start that found the conversation taken, or a send again (J25); a refusal rolls this back
    count_run_hit(&agent.agent_id)?;
    if let Some(woken) = &request.woken {
        let note = crate::agent_watch::tell::metadata(true);
        mode_note::store_parts(facade, &RunRow::of(&run), &[step::Part::text(&request.text)], &note)?;
        crate::agent_watch::tell::mark_told(facade, &woken.told)?;
        return Ok(Begun::Started(Started {
            run_id,
            conversation_id,
            state,
            queued: false,
            existing: false,
        }));
    }
    let page = request.page.as_ref().map(|page| json!(page));
    let metadata = message_metadata(request.tail.as_deref(), page.as_ref(), request.said.as_ref());
    step::append_message(
        facade,
        &conversation_id,
        Some(&run_id),
        "user",
        Some(&request.user_id),
        request.client_message_id.as_deref(),
        &step::message_parts(&request.text, &request.attachments),
        metadata.as_ref(),
        None,
    )?;
    if let (Some(index), RunState::Submitted) = (mentions, state) {
        crate::skills::mention::append(
            facade,
            index,
            &conversation_id,
            &run_id,
            &request.user_id,
            request.surface,
            &request.text,
        )?;
    }
    Ok(Begun::Started(Started {
        run_id,
        conversation_id,
        state,
        queued: false,
        existing: false,
    }))
}

/// Take the conversation's one active run for `run_id`, with a conditional update: true when it was free.
///
/// # Errors
///
/// Returns an error when the row cannot be written.
pub fn take_active(facade: &EntityFacade, conversation_id: &str, run_id: &str) -> Result<bool, Error> {
    in_tx(facade, || take_active_in_tx(facade, conversation_id, run_id))
}

fn take_active_in_tx(facade: &EntityFacade, conversation_id: &str, run_id: &str) -> Result<bool, Error> {
    let updated = facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .condition(crate::conversation::native_condition())
        .condition(Condition::or(vec![
            Condition::is_null("activeRunId"),
            Condition::equals("activeRunId", Value::string(run_id)),
        ]))
        .for_update(true)
        .disable_authz()
        .update_all([("activeRunId".to_string(), Value::string(run_id))])?;
    if updated > 0 {
        return Ok(true);
    }
    // the row may already name this run, which update_all leaves unchanged
    Ok(facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .condition(crate::conversation::native_condition())
        .disable_authz()
        .one()?
        .and_then(|row| text_of(&row, "activeRunId"))
        .as_deref()
        == Some(run_id))
}

/// Clear the conversation's active run when it is `run_id`.
///
/// # Errors
///
/// Returns an error when the row cannot be written.
pub fn clear_active(facade: &EntityFacade, conversation_id: &str, run_id: &str) -> Result<(), Error> {
    in_tx(facade, || {
        facade
            .find(CONVERSATION)?
            .eq("conversationId", Value::string(conversation_id))
            .eq("activeRunId", Value::string(run_id))
            .for_update(true)
            .disable_authz()
            .update_all([("activeRunId".to_string(), Value::Null)])?;
        Ok(())
    })
}

/// Store input for a run, in the transaction in place: its kind (`AgikMessage`, `AgikAnswer`, `AgikDecision`,
/// `AgikRemote`, `AgikWait`, `AgikTask`), text and data, and the `<context>` tail of a message.
pub(crate) fn add_input(
    facade: &EntityFacade,
    run_id: &str,
    user_id: &str,
    kind_enum_id: &str,
    text: &str,
    data: Option<&Json>,
    tail: Option<&str>,
) -> Result<String, Error> {
    add_input_with(facade, run_id, user_id, kind_enum_id, text, data, tail, None)
}

/// [`add_input`] of a message with the client's own id of it, which the folded message keeps.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_input_with(
    facade: &EntityFacade,
    run_id: &str,
    user_id: &str,
    kind_enum_id: &str,
    text: &str,
    data: Option<&Json>,
    tail: Option<&str>,
    client_message_id: Option<&str>,
) -> Result<String, Error> {
    let mut row = facade.make_value(INPUT)?;
    row.set_sequenced_id_primary(facade)?;
    row.set("agentRunId", Value::string(run_id));
    row.set("inputKindEnumId", Value::string(kind_enum_id));
    row.set("userId", Value::string(user_id));
    row.set("messageText", Value::string(text));
    let mut data = data.cloned();
    if let Some(tail) = tail.filter(|tail| !tail.is_empty()) {
        let mut object = match data.take() {
            Some(Json::Object(map)) => map,
            Some(other) => serde_json::Map::from_iter([("value".to_string(), other)]),
            None => serde_json::Map::new(),
        };
        object.insert("tail".to_string(), json!(tail));
        data = Some(Json::Object(object));
    }
    if let Some(data) = data {
        row.set("dataJson", Value::string(data.to_string()));
    }
    if let Some(client_message_id) = client_message_id {
        row.set("clientMessageId", Value::string(client_message_id));
    }
    row.set("receivedDate", stamp(now_millis()));
    row.create(facade)?;
    Ok(text_of(&row, "inputId").unwrap_or_default())
}

/// What a message the user sent before with `client_message_id` became: the run it started or went to, so the same
/// send again changes nothing. `None` when there is none (or no id).
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn existing_message(
    facade: &EntityFacade,
    user_id: &str,
    client_message_id: Option<&str>,
) -> Result<Option<Started>, Error> {
    let Some(client_message_id) = client_message_id.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let message = facade
        .find(MESSAGE)?
        .eq("userId", Value::string(user_id))
        .eq("clientMessageId", Value::string(client_message_id))
        .disable_authz()
        .one()?;
    let (run_id, queued) = match message.and_then(|row| text_of(&row, "agentRunId")) {
        Some(run_id) => {
            // a message folded into a run that was active when it came was queued
            let folded = facade
                .find(INPUT)?
                .eq("userId", Value::string(user_id))
                .eq("clientMessageId", Value::string(client_message_id))
                .disable_authz()
                .count()?
                > 0;
            (run_id, folded)
        }
        None => match facade
            .find(INPUT)?
            .eq("userId", Value::string(user_id))
            .eq("clientMessageId", Value::string(client_message_id))
            .disable_authz()
            .one()?
            .and_then(|row| text_of(&row, "agentRunId"))
        {
            Some(run_id) => (run_id, true),
            None => return Ok(None),
        },
    };
    Ok(load_run(facade, &run_id)?.map(|run| Started {
        run_id: run.run_id,
        conversation_id: run.conversation_id,
        state: run.state,
        queued,
        existing: true,
    }))
}

/// Count a new run of `agent_id` against the user's AT_LLM tarpit (`agent:<agentId>`): one hit per run, never per
/// step or per message. A user over the limit is refused with the seconds to wait.
///
/// # Errors
///
/// Returns the tarpit's refusal ([`moqui_core::context::ErrorKind::Tarpit`], with `retry_after`).
pub fn count_run_hit(agent_id: &str) -> Result<(), Error> {
    let name = format!("agent:{agent_id}");
    ExecutionContext::with_current(|ec| -> Result<(), Error> {
        ec.push_checked("AT_LLM", &name, "view", Authz::NotRequired, Tarpit::Count, None)?;
        let _ = ec.pop();
        Ok(())
    })
    .unwrap_or(Ok(()))
}

/// Input for a run from its user: a message (folded in as steering while the run works), an answer to its question,
/// a decision, or a remote agent's reply. A paused run resumes with it. `kind` is the `AgentInputKind` `enumCode`.
///
/// # Errors
///
/// Returns an error when there is no such run of the user, it has ended, or the rows cannot be written.
pub fn submit_input(
    factory: &Arc<ExecutionContextFactory>,
    run_id: &str,
    user_id: &str,
    kind: &str,
    text: &str,
    data: Option<&Json>,
) -> Result<RunState, Error> {
    let facade = facade_of(factory)?;
    let kind_enum_id = match kind {
        "message" => "AgikMessage",
        "answer" => "AgikAnswer",
        // an approval is decided only through decide#AgentApproval, by its user in an interactive session
        "decision" => {
            return Err(crate::refused(
                moqui_core::context::ErrorKind::BadRequest,
                "an approval is decided with decide#AgentApproval, not as run input",
            ))
        }
        "remote" => "AgikRemote",
        other => {
            return Err(crate::refused(
                moqui_core::context::ErrorKind::BadRequest,
                format!("{other} is not a kind of run input"),
            ))
        }
    };
    quietly(|| {
        let run = load_run(&facade, run_id)?
            .filter(|run| run.user_id == user_id)
            .ok_or_else(|| {
                crate::refused(
                    moqui_core::context::ErrorKind::NotFound,
                    format!("there is no agent run {run_id}"),
                )
            })?;
        if run.state.is_terminal() {
            return Err(crate::refused(
                moqui_core::context::ErrorKind::Conflict,
                format!("agent run {run_id} has ended"),
            ));
        }
        // its watcher alone says what it waited on (run/waits.rs); the user writes a message
        if run.state.is_paused() && run.pause_kind.is_some_and(PauseKind::goes_on_alone) && kind != "message" {
            return Err(crate::refused(
                moqui_core::context::ErrorKind::Conflict,
                format!("agent run {run_id} does not wait for an answer"),
            ));
        }
        // a form's answer must fit the form before the run takes it
        if kind == "answer" && run.pause_kind == Some(PauseKind::Question) {
            if let Some(question_id) = &run.pause_ref {
                crate::tools::ask::check_answer(&facade, question_id, data)
                    .map_err(|text| crate::refused(moqui_core::context::ErrorKind::BadRequest, text))?;
            }
        }
        in_tx(&facade, || {
            add_input(&facade, run_id, user_id, kind_enum_id, text, data, None)?;
            // input with the words of another run, one that keeps to local models, holds this conversation to them
            let other = kind != "remote" && model::context_run().is_some_and(|context| context != run_id);
            if other && model::started_local(&crate::facade(factory), &facade, &StartRequest::default()) {
                model::hold_local(&facade, &run.conversation_id)?;
            }
            // input from a narrowed context drives the run no wider than a run it starts
            narrow::narrow_by_input(&facade, run_id, user_id)
        })?;
        // a run waiting for an approval or a hand-off goes on only with its decision or the user's save; a message
        // meanwhile waits for the step after it
        let decided_elsewhere = matches!(run.pause_kind, Some(PauseKind::Approval | PauseKind::Handoff));
        if run.state.is_paused() && !decided_elsewhere {
            resume(factory, &facade, run_id)?;
        }
        Ok(load_run(&facade, run_id)?.map_or(run.state, |run| run.state))
    })
}

/// A paused run goes on with the input the runtime gave it (an approval's decision, a hand-off's outcome); one that is
/// not paused is left as it is.
///
/// # Errors
///
/// Returns an error when the run cannot be resumed (another node holds it, the rows cannot be written).
pub(crate) fn resume_paused(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    run_id: &str,
) -> Result<(), Error> {
    resume(factory, facade, run_id)
}

/// A paused run goes on: a budget pause is decided here (continue raises the caps it reached; anything else ends the
/// run), any other pause moves the run to Working and queues a step, which resumes the paused tool call with the
/// input.
fn resume(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, run_id: &str) -> Result<(), Error> {
    let Some(run) = load_run(facade, run_id)? else {
        return Ok(());
    };
    if !run.state.is_paused() {
        return Ok(());
    }
    // an MCP call's run has no model loop: it goes on with the client's retry of the call (MRTR), which reads the
    // decision (crate::mcp)
    if run.surface == Surface::Mcp {
        return Ok(());
    }
    // a presenter run goes on at the node of its session's browser, which acts on it (plans/archive/Assist-Presenter.md
    // §2.2)
    if run.surface == Surface::Presenter && crate::presenter::resume_elsewhere(factory, run_id) {
        return Ok(());
    }
    waits::end_for_message(facade, &run)?;
    let engine = engine(factory);
    let mut sink = EventSink::new(factory, facade, run_id, &run.user_id);
    if run.pause_kind == Some(PauseKind::Budget) {
        let inputs = step::open_inputs(facade, run_id)?;
        let go_on = inputs.iter().any(|input| input.kind == "message" || affirmative(input));
        if let Some(question_id) = &run.pause_ref {
            step::answer_question(facade, question_id, &json!({"continue": go_on}))?;
            sink.emit(
                "question.answered",
                json!({"questionId": question_id, "continue": go_on}),
            );
        }
        // an answer is used up here; a message stays for the next step to fold in
        for input in inputs.iter().filter(|input| input.kind != "message") {
            step::consume_input(facade, &input.input_id)?;
        }
        if !go_on {
            return transition(
                facade,
                &mut sink,
                run_id,
                RunState::Canceled,
                &Change::reason("the user stopped the run at its budget").unleased(),
            );
        }
        let agent = AgentDef::load(facade, &run.agent_id)?.unwrap_or_default();
        let llm = crate::facade(factory);
        let conf = &llm.conf().limits;
        let user_steps = run
            .caps
            .interactive()
            .then(|| crate::turns::user_turns(&run.user_id, conf))
            .flatten();
        let base = RunLimits::of(&agent, conf, &RunLimits::default(), user_steps);
        in_tx(facade, || raise_caps(facade, &run, &base))?;
    }
    let Some(generation) = lease::claim_generation(facade, run_id, engine.node(), lease::lease_millis(factory))? else {
        return Err(Error::new(format!("agent run {run_id} is held by another node")));
    };
    // a step of this node's older holding that still runs stops, and writes nothing more (HL-042)
    engine.claimed(run_id, generation);
    sink.hold_at(Some(generation));
    transition(facade, &mut sink, run_id, RunState::Working, &Change::default())?;
    submit_when_committed(factory, facade, run_id, generation)
}

fn affirmative(input: &step::OpenInput) -> bool {
    if let Some(data) = &input.data {
        if let Some(flag) = data.get("continue").and_then(Json::as_bool) {
            return flag;
        }
        if let Some(choice) = data.get("choice").and_then(Json::as_str) {
            return choice.eq_ignore_ascii_case("continue");
        }
    }
    matches!(
        input.text.trim().to_ascii_lowercase().as_str(),
        "continue" | "yes" | "y" | "ok" | "go on"
    )
}

/// Raise each cap the run has reached by its base amount.
fn raise_caps(facade: &EntityFacade, run: &RunRow, base: &RunLimits) -> Result<(), Error> {
    let Some(mut row) = facade
        .find(RUN)?
        .eq("agentRunId", Value::string(&run.run_id))
        .for_update(true)
        .disable_authz()
        .one()?
    else {
        return Ok(());
    };
    let caps = &run.limits;
    // a worker's tokens and cost are a share of its manager's, which no answer to the worker makes larger
    let shared = run.parent_run_id.is_some();
    let (aside_tokens, aside_cost) = tasks::aside(facade, &run.run_id)?;
    if let (Some(max), Some(add)) = (caps.max_steps, base.max_steps) {
        // a standard model's tool calls follow the step cap when the run has none of its own (`Budget::turn_tool_calls`)
        if run.step_count >= max || (caps.max_tool_calls.is_none() && run.tool_call_count >= max) {
            row.set("maxSteps", Value::I64(i64::from(max + add)));
        }
    }
    if let Some(max) = caps.max_tool_calls {
        if run.tool_call_count >= max {
            row.set(
                "maxToolCalls",
                Value::I64(i64::from(max + base.max_tool_calls.unwrap_or(max))),
            );
        }
    }
    if let Some(max) = caps.max_tokens.filter(|_| !shared) {
        if run.input_tokens + run.output_tokens + aside_tokens >= max {
            let add = base.max_tokens.unwrap_or(max);
            row.set("maxTokens", Value::I64(i64::try_from(max + add).unwrap_or(i64::MAX)));
        }
    }
    if let Some(max) = caps.max_cost.filter(|_| !shared) {
        if run.cost + aside_cost >= max {
            row.set("maxCost", Value::Decimal(max + base.max_cost.unwrap_or(max)));
        }
    }
    if let (Some(max), Some(add)) = (caps.max_run_seconds, base.max_run_seconds) {
        if u64::try_from(run.active_seconds).unwrap_or(0) >= max {
            row.set(
                "maxRunSeconds",
                Value::I64(i64::try_from(max + add).unwrap_or(i64::MAX)),
            );
        }
    }
    row.update(facade)?;
    Ok(())
}

/// Ask a run to stop (cancel, or the drawer's Stop, which keeps the partial answer: the text streamed so far is
/// stored either way). A run that holds no worker (submitted with none, or paused) is Canceled now; a run this node
/// works hears it at once through its token, one another node works at that node's next renewal. A service call
/// already running finishes; nothing after it starts. `user_id` is the owner, checked when given.
///
/// # Errors
///
/// Returns an error when there is no such run (of the user), or the rows cannot be written.
pub fn cancel_run(
    factory: &Arc<ExecutionContextFactory>,
    run_id: &str,
    user_id: Option<&str>,
) -> Result<RunState, Error> {
    let facade = facade_of(factory)?;
    let engine = engine(factory);
    quietly(|| {
        let run = load_run(&facade, run_id)?
            .filter(|run| user_id.is_none_or(|user_id| run.user_id == user_id))
            .ok_or_else(|| {
                crate::refused(
                    moqui_core::context::ErrorKind::NotFound,
                    format!("there is no agent run {run_id}"),
                )
            })?;
        if run.state.is_terminal() {
            return Ok(run.state);
        }
        in_tx(&facade, || {
            facade
                .find(RUN)?
                .eq("agentRunId", Value::string(run_id))
                .for_update(true)
                .disable_authz()
                .update_all([("cancelRequested".to_string(), Value::string("Y"))])
        })?;
        // as it is now: one that paused just before did not see the request, one that pauses from here on does
        // ([`transition`])
        let run = load_run(&facade, run_id)?.unwrap_or(run);
        if run.state.is_terminal() {
            return Ok(run.state);
        }
        let local = engine.local_if(run_id);
        if let Some(local) = &local {
            local.cancel.cancel();
        }
        let idle = run.state.is_paused()
            || (run.state == RunState::Submitted
                && local.as_ref().is_none_or(|local| !local.busy.load(Ordering::SeqCst))
                && run.lease_owner.as_deref().is_none_or(|owner| owner == engine.node()));
        if idle {
            let mut sink = EventSink::new(factory, &facade, run_id, &run.user_id);
            transition(
                &facade,
                &mut sink,
                run_id,
                RunState::Canceled,
                &Change::reason("canceled").unleased(),
            )?;
            engine.forget(run_id);
        }
        Ok(load_run(&facade, run_id)?.map_or(run.state, |run| run.state))
    })
}

/// Wait up to `timeout` for the run to end or pause, with no step of it running here. Out: its state then.
///
/// # Errors
///
/// Returns an error when there is no such run or it cannot be read.
pub fn wait_for(factory: &ExecutionContextFactory, run_id: &str, timeout: Duration) -> Result<RunState, Error> {
    let facade = facade_of(factory)?;
    let engine = engine(factory);
    let deadline = Instant::now() + timeout;
    loop {
        let run = quietly(|| load_run(&facade, run_id))?.ok_or_else(|| {
            crate::refused(
                moqui_core::context::ErrorKind::NotFound,
                format!("there is no agent run {run_id}"),
            )
        })?;
        let settled = (run.state.is_terminal() || run.state.is_paused())
            && engine
                .local_if(run_id)
                .is_none_or(|local| !local.busy.load(Ordering::SeqCst));
        if settled || Instant::now() >= deadline {
            return Ok(run.state);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// How a write needs the run's lease. Every write of the engine reads the run row for update in its transaction and
/// checks its `leaseOwner` and `leaseGeneration` first, so a node that lost the lease to another one, or a step of an
/// older holding of this node, writes nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Hold {
    /// This node holds it: a step's writes.
    #[default]
    Lease,
    /// This node holds it or no one does: a run with no worker (paused, ended, not started), and the writes after a
    /// transition gave the lease up in the same transaction.
    LeaseOrNone,
}

/// How the error of a write refused for a lost lease starts.
pub const LEASE_LOST: &str = "lease lost:";

/// Whether `error` is a write refused because another node holds the run's lease.
pub fn is_lease_lost(error: &Error) -> bool {
    error.message().contains(LEASE_LOST)
}

/// The run's row, read for update in the transaction in place, when `holder` may write it as `hold` says: a holder
/// with a generation only while the run's lease generation is still that one, whoever holds it now.
///
/// # Errors
///
/// Returns an error when there is no such run, another node holds its lease, or it was claimed again since the
/// holder's claim ([`LEASE_LOST`]).
pub(crate) fn held(facade: &EntityFacade, run_id: &str, holder: &Holder, hold: Hold) -> Result<EntityValue, Error> {
    let row = facade
        .find(RUN)?
        .eq("agentRunId", Value::string(run_id))
        .for_update(true)
        .disable_authz()
        .one()?
        .ok_or_else(|| {
            crate::refused(
                moqui_core::context::ErrorKind::NotFound,
                format!("there is no agent run {run_id}"),
            )
        })?;
    let node = holder.node();
    if let Some(mine) = holder.generation() {
        if text_of(&row, "leaseOwner").as_deref() == Some(node)
            && row
                .get("leaseExpireDate")
                .and_then(crate::millis_of)
                .is_some_and(|expiry| expiry <= moqui_core::cluster::db_now(facade))
        {
            return Err(Error::new(format!("{LEASE_LOST} agent run {run_id} lease expired")));
        }
        let generation = int_of(&row, "leaseGeneration").unwrap_or(0);
        if generation != mine {
            return Err(Error::new(format!(
                "{LEASE_LOST} agent run {run_id} was claimed again (lease generation {generation}) since {node} \
                 claimed it (generation {mine})"
            )));
        }
    }
    let owner = text_of(&row, "leaseOwner");
    match (owner.as_deref(), hold) {
        (Some(owner), _) if owner == node => Ok(row),
        (None, Hold::LeaseOrNone) => Ok(row),
        (owner, _) => Err(Error::new(format!(
            "{LEASE_LOST} agent run {run_id} is held by {}, not by {node}",
            owner.unwrap_or("no one")
        ))),
    }
}

/// What a transition also records.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Change {
    pub reason: Option<String>,
    pub pause: Option<Pause>,
    pub error: Option<(String, String)>,
    pub result: Option<Json>,
    pub hold: Hold,
    /// Leave the run as it is when a message for it or news of a task is waiting (a run about to complete goes on to fold
    /// it in), checked under the conversation's lock, which a message queued to the run takes first, and the run's, which
    /// the end of a task takes; or when a task of it is open.
    pub unless_input: bool,
}

impl Change {
    pub(crate) fn reason(reason: &str) -> Self {
        Self {
            reason: Some(reason.to_string()),
            ..Self::default()
        }
    }

    pub(crate) fn failed(code: &str, text: &str) -> Self {
        Self {
            reason: Some(text.to_string()),
            error: Some((code.to_string(), text.to_string())),
            ..Self::default()
        }
    }

    /// For a run that holds no lease, or this node's.
    pub(crate) fn unleased(mut self) -> Self {
        self.hold = Hold::LeaseOrNone;
        self
    }
}

/// Move a run to `to`, as the state table allows (a move to the state it is in does nothing), with its events and
/// signal, in one transaction (or the one in place). Leaving Working for a pause or an end gives up the lease; an end
/// clears the conversation's active run and closes the tool calls it left waiting.
///
/// An end writes the rows of two runs, a worker's and its manager's, so the database may end its transaction for another
/// one's ([`is_transaction_conflict`]): a transaction of its own is then begun again.
///
/// # Errors
///
/// Returns an error when the table does not allow the move or the rows cannot be written.
pub(crate) fn transition(
    facade: &EntityFacade,
    sink: &mut EventSink,
    run_id: &str,
    to: RunState,
    change: &Change,
) -> Result<(), Error> {
    let own = !facade.transactions_for(RUN)?.in_transaction();
    let mark = sink.mark();
    for again in 1..CONFLICTS {
        match moved(facade, sink, run_id, to, change) {
            Err(error) if own && is_transaction_conflict(&error) => {
                tracing::warn!(
                    "agent run {run_id} could not move to {}, so it is tried again: {error}",
                    to.wire()
                );
                sink.back_to(&mark);
                std::thread::sleep(std::time::Duration::from_millis(20 * again));
            }
            other => return other,
        }
    }
    moved(facade, sink, run_id, to, change)
}

/// How often [`transition`] begins its transaction in all.
const CONFLICTS: u64 = 6;

fn moved(
    facade: &EntityFacade,
    sink: &mut EventSink,
    run_id: &str,
    to: RunState,
    change: &Change,
) -> Result<(), Error> {
    in_tx(facade, || {
        let mut row = held(facade, run_id, sink.holder(), change.hold)?;
        let run = RunRow::of(&row);
        // the user stopped it while it worked its way to this pause: it ends instead, and what it would have waited on
        // goes on without it
        let stopped = Change {
            hold: change.hold,
            ..Change::reason("canceled")
        };
        let pausing = change.pause.as_ref().map(|pause| pause.kind).or(run.pause_kind);
        let (to, change) = if to.is_paused() && run.cancel_requested {
            (RunState::Canceled, &stopped)
        } else {
            (to, change)
        };
        if run.state == to {
            return Ok(());
        }
        run.state.move_to(to)?;
        if change.unless_input {
            // a message queued meanwhile holds the conversation until its input is stored: wait for it, then look
            facade
                .find(CONVERSATION)?
                .eq("conversationId", Value::string(&run.conversation_id))
                .for_update(true)
                .disable_authz()
                .one()?;
            if step::open_inputs(facade, run_id)?
                .iter()
                .any(|input| matches!(input.kind.as_str(), "message" | "task"))
                || tasks::any_open(facade, run_id)?
            {
                return Ok(());
            }
        }
        let now = now_millis();
        row.set("statusId", Value::string(to.status_id()));
        row.set(
            "statusReason",
            change.reason.as_ref().map_or(Value::Null, Value::string),
        );
        match &change.pause {
            Some(pause) => {
                row.set("pauseKindEnumId", Value::string(pause.kind.enum_id()));
                row.set("pauseRef", Value::string(&pause.reference));
                row.set("pauseExpireDate", pause.expires.map_or(Value::Null, stamp));
            }
            None => {
                row.set("pauseKindEnumId", Value::Null);
                row.set("pauseRef", Value::Null);
                row.set("pauseExpireDate", Value::Null);
            }
        }
        if to == RunState::Working && run.state == RunState::Submitted {
            row.set("startedDate", stamp(now));
        }
        if let Some((code, text)) = &change.error {
            row.set("errorCode", Value::string(code));
            row.set("errorText", Value::string(text));
        }
        if let Some(result) = &change.result {
            row.set("resultJson", Value::string(result.to_string()));
        }
        if to.is_terminal() || to.is_paused() {
            row.set("leaseOwner", Value::Null);
            row.set("leaseExpireDate", Value::Null);
        }
        if to.is_terminal() {
            row.set("endedDate", stamp(now));
        }
        row.update(facade)?;
        if to.is_terminal() {
            clear_active(facade, &run.conversation_id, run_id)?;
            if let Some(kind @ (PauseKind::Wait | PauseKind::Worker | PauseKind::Watch)) = pausing {
                step::close_waiting_call(facade, &run, kind, sink)?;
            }
            step::close_open_calls(facade, run_id, sink)?;
            // what it left waiting can no longer be decided or saved for it
            crate::approval::expire_for_run(facade, sink, run_id)?;
            // its own tasks end with it, and a worker's end is recorded for its manager
            tasks::manager_ended(facade, run_id)?;
            tasks::ended(sink.factory().as_ref(), facade, &row)?;
            // once it is committed: its workers end, and a worker's manager goes on
            workers::after_end(facade, sink.factory(), run_id, text_of(&row, "parentRunId"));
            // and what came at its end may start another
            if let Some(factory) = sink.factory() {
                let conversation_id = run.conversation_id.clone();
                facade
                    .transactions_for(RUN)?
                    .on_commit(move || crate::agent_watch::keeper::run_ended(&factory, &conversation_id))?;
            }
        }
        let parent = text_of(&row, "parentRunId");
        let was_asked = run.state.is_paused() && !run.pause_kind.is_some_and(PauseKind::goes_on_alone);
        if let (Some(parent), RunState::Working, true) = (parent, to, was_asked) {
            workers::after_resume(facade, sink.factory(), run_id, parent);
        }
        // a worker that waits on the user: its manager's conversation shows the card
        if to.is_paused() {
            if pausing.is_some_and(PauseKind::goes_on_alone) {
                waits::paused(facade, &RunRow::of(&row))?;
            }
            if let (Some(parent), Some(pause)) = (
                text_of(&row, "parentRunId"),
                change.pause.as_ref().filter(|pause| !pause.kind.goes_on_alone()),
            ) {
                workers::after_pause(facade, sink.factory(), run_id, parent, pause.kind.enum_id());
            }
        }
        let mut payload = json!({"runId": run_id, "conversationId": run.conversation_id, "state": to.wire(),
            "statusId": to.status_id(), "reason": change.reason});
        if let Some(pause) = &change.pause {
            payload["pauseKind"] = json!(pause.kind.enum_id());
            payload["pauseRef"] = json!(pause.reference);
        }
        if let Some((code, _)) = &change.error {
            payload["errorCode"] = json!(code);
        }
        sink.emit("run.state", payload.clone());
        // the page answers only for a run it knows to wait, so what it is asked comes after that
        if let Some((event_type, asked)) = change
            .pause
            .as_ref()
            .filter(|pause| pause.kind == PauseKind::Page)
            .and_then(|pause| pause.event.as_ref())
        {
            sink.emit(event_type, asked.clone());
        }
        if to.is_terminal() {
            sink.emit(
                "run.done",
                json!({"runId": run_id, "state": to.wire(), "result": change.result, "errorCode": change.error.as_ref().map(|(code, _)| code)}),
            );
        }
        if to != RunState::Working || run.state == RunState::Submitted {
            sink.signal(payload);
        }
        sink.flush()?;
        // the lease is given up: what this sink writes after is checked by the owner alone, as for a writer that
        // claimed nothing, so a resume that claims the run again at once does not refuse the step's last writes
        if to.is_terminal() || to.is_paused() {
            sink.hold_at(None);
        }
        Ok(())
    })
}
