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

//! The session supervisor (plans/agent-code/02-Orchestration.md sections 4 and 5): one live harness session per
//! thread on this node, opened from the thread's provider instance and the user's account, and one pump thread per
//! session that reads its events into the [`mirror`](super::mirror).
//!
//! - [`Supervisor::start_run`] opens or reuses the session, writes an `AgentRunAttempt` and sends the run's message as
//!   a turn. A run that finds a turn running goes back to the queue.
//! - When a run ends, the pump starts the next queued run of the thread unless the queue is held.
//! - [`Supervisor::interrupt`] asks the harness to stop. A harness that does not end the turn in
//!   [`UNRESPONSIVE_AFTER`] is killed and the run ends `AgrInterrupted` with reason `unresponsive`.
//! - Native refs stay on `AgentHarnessThread`, so the next session resumes the thread after a restart.
//!
//! The pump holds the session lock only while it reads one event (at most [`POLL`]), so a command waits at most that
//! long to reach the session.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::mirror::{self, RunTarget};
use super::{
    ACCOUNT, ATTEMPT, ATTEMPT_FIRST, ATTEMPT_RECOVERY, FAILED, HARNESS_THREAD, INPUT, MAX_ATTEMPTS, MESSAGE, PART,
    PROVIDER, QUEUED, RUN, SESSION, SUBMITTED,
};
use crate::checkpoint;
use crate::driver::claude::ClaudeDriver;
use crate::driver::codex::CodexDriver;
use crate::driver::{
    Decision, DriverError, HarnessDriver, HarnessEvent, OpenSession, RuntimeMode, SessionRuntime, TurnEnd,
};
use crate::host::ProcessHost;
use crate::order_key;
use crate::shell::CONVERSATION;
use crate::support::{in_tx, int_of, now_millis, stamp, text_of};

/// How long the pump waits for one event before it checks the session again.
pub const POLL: Duration = Duration::from_millis(200);
/// How long a harness has to end a turn after an interrupt (section 5).
pub const UNRESPONSIVE_AFTER: Duration = Duration::from_secs(15);
/// Sessions one node runs at once, when nothing sets it.
pub const DEFAULT_MAX_SESSIONS: usize = 8;

const WORK_ROOT: &str = "moqui.agent.code.AgentWorkRoot";
const CHECKPOINT: &str = "moqui.agent.code.AgentCheckpoint";
const PROJECT: &str = "moqui.agent.code.AgentProject";
const PROVIDER_ENV: &str = "moqui.agent.code.AgentProviderInstanceEnv";

/// What [`Supervisor::start_run`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Started {
    /// The turn was sent.
    Sent { attempt_seq: i64 },
    /// The run is not submitted (cancelled or started already): nothing to do.
    Skipped,
    /// A turn runs on the thread: the run went back to the queue.
    Queued,
    /// The run failed before its turn (no provider, a 4th attempt, a harness that refused the turn).
    Failed(String),
}

#[derive(Default)]
struct LiveState {
    target: Option<RunTarget>,
    lease_gen: Option<i64>,
    lease_renewed: Option<Instant>,
    interrupt_at: Option<Instant>,
    closed: bool,
}

struct Live {
    conversation_id: String,
    user_id: String,
    harness_session_id: String,
    harness_thread_id: String,
    session: Mutex<Option<Box<dyn SessionRuntime>>>,
    state: Mutex<LiveState>,
    /// Callers waiting for `session`; the pump lets them go first.
    wanted: AtomicUsize,
}

impl Live {
    /// The session, after the pump's current wait (at most [`POLL`]).
    fn session(&self) -> MutexGuard<'_, Option<Box<dyn SessionRuntime>>> {
        self.wanted.fetch_add(1, Ordering::AcqRel);
        let guard = lock(&self.session);
        self.wanted.fetch_sub(1, Ordering::AcqRel);
        guard
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The live sessions of this node.
pub struct Supervisor {
    host: ProcessHost,
    unresponsive_after: Duration,
    live: Mutex<BTreeMap<String, Arc<Live>>>,
    /// Runs ended by this supervisor, and the signal each end gives.
    ends: Mutex<u64>,
    ended: Condvar,
}

static GLOBAL: OnceLock<Arc<Supervisor>> = OnceLock::new();

/// Set the node's supervisor; a second call keeps the first.
pub fn install(supervisor: Arc<Supervisor>) -> Arc<Supervisor> {
    GLOBAL.get_or_init(|| supervisor).clone()
}

/// The node's supervisor when one was installed or used; never makes one.
#[must_use]
pub fn installed() -> Option<Arc<Supervisor>> {
    GLOBAL.get().cloned()
}

/// The node's supervisor. Without [`install`], its logs go to `<temp>/moqui-agent-code/logs` and it runs
/// [`DEFAULT_MAX_SESSIONS`] (DECISIONS-FOR-REVIEW.md row 15).
pub fn global() -> Arc<Supervisor> {
    GLOBAL
        .get_or_init(|| {
            Supervisor::new(
                ProcessHost::new(std::env::temp_dir().join("moqui-agent-code/logs"), DEFAULT_MAX_SESSIONS),
                UNRESPONSIVE_AFTER,
            )
        })
        .clone()
}

/// The driver of a `driverEnumId`.
#[must_use]
pub fn driver_of(enum_id: &str) -> Option<&'static dyn HarnessDriver> {
    match enum_id {
        "AghdClaude" => Some(&ClaudeDriver),
        "AghdCodex" => Some(&CodexDriver),
        "AghdGrok" => Some(&crate::driver::acp::GROK),
        "AghdAcpLocal" => Some(&crate::driver::acp::LOCAL),
        "AghdAcpRegistry" => Some(&crate::driver::acp::REGISTRY),
        // Kiro is dropped on purpose (plan 21b-3 §1); the other flavors wait for their qualification
        _ => None,
    }
}

/// The runtime mode of an `AgentRuntimeMode` enum id and an interaction mode. Plan interaction is plan mode; a mode
/// the harness does not offer runs supervised (section 4.4).
#[must_use]
pub fn runtime_mode(enum_id: Option<&str>, interaction: Option<&str>) -> RuntimeMode {
    if interaction == Some("AgimPlan") {
        return RuntimeMode::Plan;
    }
    match enum_id {
        Some("AgrmFull") => RuntimeMode::FullAccess,
        Some("AgrmAutoEdits") => RuntimeMode::AutoAcceptEdits,
        Some("AgrmReadOnly") => RuntimeMode::Plan,
        _ => RuntimeMode::Supervised,
    }
}

/// The launch arguments of an instance: a JSON array of strings, else words split on white space.
#[must_use]
pub fn launch_args(text: Option<&str>) -> Vec<String> {
    let Some(text) = text.map(str::trim).filter(|text| !text.is_empty()) else {
        return Vec::new();
    };
    if text.starts_with('[') {
        if let Ok(args) = serde_json::from_str::<Vec<String>>(text) {
            return args;
        }
    }
    text.split_whitespace().map(str::to_string).collect()
}

/// The variable that points a harness at its account home.
#[must_use]
pub fn home_variable(driver_enum_id: &str) -> Option<&'static str> {
    match driver_enum_id {
        "AghdClaude" => Some("CLAUDE_CONFIG_DIR"),
        "AghdCodex" => Some("CODEX_HOME"),
        _ => None,
    }
}

fn one(facade: &EntityFacade, entity: &str, field: &str, id: &str) -> Result<Option<EntityValue>, Error> {
    facade.find(entity)?.eq(field, Value::string(id)).disable_authz().one()
}

fn run_row(facade: &EntityFacade, run_id: &str) -> Result<EntityValue, Error> {
    one(facade, RUN, "agentRunId", run_id)?.ok_or_else(|| Error::new(format!("there is no agent run {run_id}")))
}

/// The text of the run's user message: its text parts in order.
fn run_text(facade: &EntityFacade, run_id: &str) -> Result<String, Error> {
    let messages = facade
        .find(MESSAGE)?
        .eq("agentRunId", Value::string(run_id))
        .eq("role", Value::string("user"))
        .order_by("messageSeq", false)
        .disable_authz()
        .list()?;
    let mut text = Vec::new();
    for message in messages.iter() {
        let id = text_of(message, "agentMessageId").unwrap_or_default();
        let parts = facade
            .find(PART)?
            .eq("agentMessageId", Value::string(&id))
            .eq("partKindEnumId", Value::string("AgpkText"))
            .order_by("partSeq", false)
            .disable_authz()
            .list()?;
        let body: String = parts
            .iter()
            .filter_map(|part| crate::support::body_of(part, "textValue"))
            .collect();
        if !body.is_empty() {
            text.push(body);
        }
    }
    Ok(text.join("\n\n"))
}

/// End a run that never reached the harness.
fn fail_run(facade: &EntityFacade, run_id: &str, code: &str, text: &str) -> Result<(), Error> {
    let _append = super::chain::append_lock(run_id);
    in_tx(facade, RUN, || {
        let mut run = super::lease::lock_run(facade, run_id)?.ok_or_else(|| Error::new("missing run"))?;
        if text_of(&run, "statusId").as_deref() != Some(SUBMITTED) || text_of(&run, "leaseOwner").is_some() {
            return Ok(());
        }
        let now = now_millis();
        run.set("statusId", Value::string(FAILED));
        run.set("errorCode", Value::string(code));
        run.set("errorText", Value::string(text));
        run.set("endedDate", stamp(now));
        let seq = int_of(&run, "lastEventSeq").unwrap_or(0) + 1;
        run.set("lastEventSeq", Value::I64(seq));
        run.update(facade)?;
        let mut event = facade.make_value(super::RUN_EVENT)?;
        let payload = json!({"status": FAILED, "errorCode": code, "detail": text});
        super::chain::fill(facade, &mut event, run_id, seq, "run.done", &payload, now)?;
        event.create(facade)?;
        // Failure before a harness session opens has no event pump to wake the browser or drain the queue.
        let thread = text_of(&run, "conversationId").ok_or_else(|| Error::new("missing run thread"))?;
        let Some(user) = text_of(&run, "userId") else {
            tracing::warn!(run_id, "cannot publish a run failure without its owner");
            return Ok(());
        };
        crate::change::append(
            facade,
            &crate::change::ChangeSpec {
                change_type: "run.updated".into(),
                conversation_id: Some(thread.clone()),
                project_id: None,
                user_id: Some(user),
                payload: json!({"runId":run_id,"threadId":thread,"status":FAILED,"errorCode":code}),
            },
        )?;
        if text_of(&run, "parentRunId").is_none() {
            crate::effect::enqueue(
                facade,
                &crate::effect::EffectSpec {
                    effect_type: super::effects::QUEUE_NEXT.into(),
                    conversation_id: Some(thread.clone()),
                    payload: json!({"threadId":thread}),
                },
            )?;
        }
        Ok(())
    })
}

/// Put a run back in the queue, before the runs that wait (it was sent first).
fn requeue(facade: &EntityFacade, run_id: &str, conversation_id: &str) -> Result<(), Error> {
    in_tx(facade, RUN, || {
        let first = facade
            .find(RUN)?
            .eq("conversationId", Value::string(conversation_id))
            .eq("statusId", Value::string(QUEUED))
            .condition(Condition::is_null("parentRunId"))
            .order_by("queueOrderKey", false)
            .limit(1)
            .disable_authz()
            .list()?;
        let before = first.iter().next().and_then(|row| text_of(row, "queueOrderKey"));
        let key = order_key::key_between(None, before.as_deref()).map_err(|err| Error::new(err.to_string()))?;
        let mut run = run_row(facade, run_id)?;
        run.set("statusId", Value::string(QUEUED));
        run.set("queueOrderKey", Value::string(key));
        run.update(facade)
    })
}

/// The next queued run of the thread, made submitted; `None` with no run or a held queue.
fn take_next(facade: &EntityFacade, conversation_id: &str) -> Result<Option<String>, Error> {
    in_tx(facade, RUN, || {
        // A different node can own a submitted turn that has no local live session yet.
        let Some(_row) = facade
            .find(CONVERSATION)?
            .eq("conversationId", Value::string(conversation_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(None);
        };
        if facade
            .find(RUN)?
            .eq("conversationId", Value::string(conversation_id))
            .condition(Condition::is_null("parentRunId"))
            .condition(Condition::is_in(
                "statusId",
                super::ACTIVE.iter().map(|s| Value::string(*s)).collect(),
            ))
            .disable_authz()
            .count()?
            > 0
        {
            return Ok(None);
        }
        let queued = facade
            .find(RUN)?
            .eq("conversationId", Value::string(conversation_id))
            .eq("statusId", Value::string(QUEUED))
            .condition(Condition::is_null("parentRunId"))
            .order_by("queueOrderKey", false)
            .for_update(true)
            .disable_authz()
            .list()?;
        let Some(first) = queued.iter().next() else {
            return Ok(None);
        };
        if queued
            .iter()
            .any(|row| text_of(row, "queueHeld").as_deref() == Some("Y"))
        {
            return Ok(None);
        }
        let mut run = first.clone();
        run.set("statusId", Value::string(SUBMITTED));
        run.set("submittedDate", stamp(now_millis()));
        run.update(facade)?;
        Ok(text_of(&run, "agentRunId"))
    })
}

impl Supervisor {
    #[must_use]
    pub fn new(host: ProcessHost, unresponsive_after: Duration) -> Arc<Self> {
        Arc::new(Self {
            host,
            unresponsive_after,
            live: Mutex::new(BTreeMap::new()),
            ends: Mutex::new(0),
            ended: Condvar::new(),
        })
    }

    /// How many runs this supervisor saw end.
    #[must_use]
    pub fn ends(&self) -> u64 {
        *lock(&self.ends)
    }

    /// Block until at least `count` runs ended, or `timeout` passed; whether they did. Woken by each end, not by a
    /// timer.
    pub fn wait_for_ends(&self, count: u64, timeout: Duration) -> bool {
        let guard = lock(&self.ends);
        let (guard, _) = self
            .ended
            .wait_timeout_while(guard, timeout, |ends| *ends < count)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard >= count
    }

    fn note_end(&self) {
        *lock(&self.ends) += 1;
        self.ended.notify_all();
    }

    /// Block until `check` holds, or `timeout` passed; whether it held. `check` runs again after each harness event
    /// this supervisor writes, not on a timer.
    pub fn wait_until(&self, timeout: Duration, mut check: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        let mut guard = lock(&self.ends);
        loop {
            if check() {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            guard = self
                .ended
                .wait_timeout(guard, left)
                .map_or_else(|err| err.into_inner().0, |(guard, _)| guard);
        }
    }

    fn note_event(&self) {
        let _guard = lock(&self.ends);
        self.ended.notify_all();
    }

    /// The live sessions.
    #[must_use]
    pub fn sessions(&self) -> usize {
        lock(&self.live).len()
    }

    fn live_of(&self, conversation_id: &str) -> Option<Arc<Live>> {
        lock(&self.live)
            .get(conversation_id)
            .filter(|live| !lock(&live.state).closed)
            .cloned()
    }

    /// Whether this node holds a live session for the thread.
    #[must_use]
    pub fn has_thread(&self, conversation_id: &str) -> bool {
        self.live_of(conversation_id).is_some()
    }

    /// The run a thread's session works on now.
    #[must_use]
    pub fn active_run(&self, conversation_id: &str) -> Option<String> {
        self.live_of(conversation_id)
            .and_then(|live| lock(&live.state).target.as_ref().map(|target| target.run_id.clone()))
    }

    /// Send the submitted run `run_id` to its thread's harness.
    ///
    /// # Errors
    ///
    /// A storage failure, or a harness that does not start (the effect tries again).
    pub fn start_run(self: &Arc<Self>, facade: &EntityFacade, run_id: &str) -> Result<Started, Error> {
        let run = run_row(facade, run_id)?;
        if text_of(&run, "statusId").as_deref() != Some(SUBMITTED) {
            return Ok(Started::Skipped);
        }
        let conversation_id = text_of(&run, "conversationId").unwrap_or_default();
        let conversation = one(facade, CONVERSATION, "conversationId", &conversation_id)?
            .ok_or_else(|| Error::new(format!("there is no thread {conversation_id}")))?;
        if !crate::backup::effects_open(facade)? {
            let text = "restore gate is closed".to_string();
            fail_run(facade, run_id, "restore_closed", &text)?;
            return Ok(Started::Failed(text));
        }
        let project = text_of(&conversation, "projectId").unwrap_or_default();
        let provider = text_of(&run, "providerInstanceId")
            .or_else(|| text_of(&conversation, "providerInstanceId"))
            .unwrap_or_default();
        if let Err(denied) = crate::ops::admit(
            facade,
            crate::ops::Effect::StartRun,
            &crate::ops::Target {
                project,
                provider,
                ..Default::default()
            },
            run_id,
            now_millis(),
        )? {
            let text = format!("blocked by kill switch {:?}:{}", denied.scope, denied.scope_id);
            fail_run(facade, run_id, "kill_switch", &text)?;
            return Ok(Started::Failed(text));
        }
        let live = match self.live_of(&conversation_id) {
            Some(live) => live,
            None => match self.open(facade, &conversation, &run) {
                Ok(live) => live,
                Err(Opened::Refused(text)) => {
                    fail_run(facade, run_id, "provider_unavailable", &text)?;
                    return Ok(Started::Failed(text));
                }
                Err(Opened::Failed(err)) => return Err(err),
            },
        };
        let mut state = lock(&live.state);
        if state.target.is_some() {
            drop(state);
            requeue(facade, run_id, &conversation_id)?;
            return Ok(Started::Queued);
        }
        let attempts = facade
            .find(ATTEMPT)?
            .eq("runId", Value::string(run_id))
            .disable_authz()
            .count()?;
        if attempts >= MAX_ATTEMPTS {
            drop(state);
            let text = format!("the turn was tried {attempts} times");
            fail_run(facade, run_id, "restart_loop", &text)?;
            return Ok(Started::Failed(text));
        }
        let attempt_seq = attempts + 1;
        let now = moqui_core::cluster::db_now(facade);
        let owner = super::lease::local_owner();
        let Some(lease_gen) = super::lease::claim(facade, run_id, &owner, super::lease::DEFAULT_LEASE_MS, now)? else {
            drop(state);
            return Ok(Started::Skipped);
        };
        in_tx(facade, RUN, || {
            let mut run =
                super::lease::lock_run(facade, run_id)?.ok_or_else(|| Error::new("the claimed run is missing"))?;
            if !super::lease::owns(&run, &owner, lease_gen, moqui_core::cluster::db_now(facade))
                || text_of(&run, "statusId").as_deref() != Some(SUBMITTED)
                || text_of(&run, "cancelRequested").as_deref() == Some("Y")
            {
                return Err(Error::new("the claimed run is no longer eligible"));
            }
            let mut attempt = facade.make_value(ATTEMPT)?;
            attempt.set("runId", Value::string(run_id));
            attempt.set("attemptSeq", Value::I64(attempt_seq));
            attempt.set(
                "reasonEnumId",
                Value::string(if attempt_seq == 1 {
                    ATTEMPT_FIRST
                } else {
                    ATTEMPT_RECOVERY
                }),
            );
            attempt.set("statusId", Value::string(SUBMITTED));
            attempt.set("harnessThreadId", Value::string(&live.harness_thread_id));
            attempt.set("startedDate", stamp(now));
            attempt.create(facade)?;
            run.set("harnessThreadId", Value::string(&live.harness_thread_id));
            run.set("attempt", Value::I64(attempt_seq));
            run.update(facade)
        })?;
        let text = run_text(facade, run_id)?;
        checkpoint_before(facade, &conversation, &run);
        let target = RunTarget {
            run_id: run_id.to_string(),
            conversation_id: conversation_id.clone(),
            user_id: live.user_id.clone(),
            harness_session_id: live.harness_session_id.clone(),
            harness_thread_id: live.harness_thread_id.clone(),
            attempt_seq,
            lease: Some((owner.clone(), lease_gen)),
        };
        state.target = Some(target.clone());
        state.lease_gen = Some(lease_gen);
        state.lease_renewed = Some(Instant::now());
        state.interrupt_at = None;
        drop(state);
        let sent = {
            let mut session = live.session();
            match session.as_mut() {
                Some(session) => session
                    .start_turn(&text)
                    .map(|()| session.turn_ref().map(str::to_string)),
                None => Err(DriverError::Io("the session is stopped".into())),
            }
        };
        match sent {
            Ok(turn_ref) => {
                let mut attempt = facade
                    .find(ATTEMPT)?
                    .eq("runId", Value::string(run_id))
                    .eq("attemptSeq", Value::I64(attempt_seq))
                    .disable_authz()
                    .one()?
                    .ok_or_else(|| Error::new("the attempt row is missing"))?;
                // Claude names no turn: the accepted write is the proof
                let turn_ref = turn_ref.unwrap_or_else(|| format!("{}#{attempt_seq}", live.harness_session_id));
                attempt.set("harnessTurnRef", Value::string(turn_ref));
                attempt.update(facade)?;
                Ok(Started::Sent { attempt_seq })
            }
            Err(DriverError::TurnActive) => {
                {
                    let mut st = lock(&live.state);
                    st.target = None;
                    st.lease_gen = None;
                    st.lease_renewed = None;
                }
                let _ = super::lease::release(facade, run_id, &owner, lease_gen);
                requeue(facade, run_id, &conversation_id)?;
                Ok(Started::Queued)
            }
            Err(err) => {
                let text = err.to_string();
                mirror::apply(
                    facade,
                    &target,
                    &HarnessEvent::TurnDone {
                        reason: TurnEnd::Failed,
                        detail: Some(text.clone()),
                    },
                )?;
                {
                    let mut st = lock(&live.state);
                    st.target = None;
                    st.lease_gen = None;
                    st.lease_renewed = None;
                }
                let _ = super::lease::release(facade, run_id, &owner, lease_gen);
                Ok(Started::Failed(text))
            }
        }
    }

    /// Add the steer input `input_id` to the running turn of run `run_id`.
    ///
    /// # Errors
    ///
    /// When the run's turn is not live on this node or the harness refuses the text.
    pub fn steer(&self, facade: &EntityFacade, run_id: &str, input_id: &str) -> Result<(), Error> {
        let input = one(facade, INPUT, "inputId", input_id)?.ok_or_else(|| Error::new("there is no such input"))?;
        if text_of(&input, "consumedDate").is_some() {
            return Ok(());
        }
        let run = run_row(facade, run_id)?;
        let conversation_id = text_of(&run, "conversationId").unwrap_or_default();
        let live = self
            .live_of(&conversation_id)
            .filter(|live| {
                lock(&live.state)
                    .target
                    .as_ref()
                    .is_some_and(|target| target.run_id == run_id)
            })
            .ok_or_else(|| Error::new(format!("run {run_id} has no live turn")))?;
        let text = crate::support::body_of(&input, "messageText").unwrap_or_default();
        live.session()
            .as_mut()
            .ok_or_else(|| Error::new("the session is stopped"))?
            .steer_turn(&text)
            .map_err(|err| Error::new(err.to_string()))?;
        let mut input = input;
        input.set("consumedDate", stamp(now_millis()));
        input.update(facade)?;
        if let Some(target) = lock(&live.state).target.clone() {
            // the consumed input is a stored event of the run
            mirror::apply(
                facade,
                &target,
                &HarnessEvent::Protocol {
                    message: format!("input.consumed {input_id}"),
                },
            )?;
        }
        Ok(())
    }

    /// Ask the harness to stop run `run_id`'s turn. A run with no live turn ends interrupted here.
    ///
    /// # Errors
    ///
    /// A storage failure.
    pub fn interrupt(&self, facade: &EntityFacade, run_id: &str) -> Result<(), Error> {
        let run = run_row(facade, run_id)?;
        let conversation_id = text_of(&run, "conversationId").unwrap_or_default();
        let live = self.live_of(&conversation_id).filter(|live| {
            lock(&live.state)
                .target
                .as_ref()
                .is_some_and(|target| target.run_id == run_id)
        });
        let Some(live) = live else {
            let status = text_of(&run, "statusId").unwrap_or_default();
            if super::is_active(&status) || status == QUEUED {
                end_without_turn(facade, &run, "interrupted before the harness had the turn")?;
            }
            return Ok(());
        };
        lock(&live.state).interrupt_at.get_or_insert_with(Instant::now);
        let asked = live.session().as_mut().map(|session| session.interrupt_turn());
        if let Some(Err(err)) = asked {
            tracing::warn!(run_id, error = %err, "the harness did not take the interrupt");
        }
        Ok(())
    }

    /// Answer the approval `request_ref` of run `run_id`. False when no live session holds the request: the
    /// approval is then marked `notResumable`.
    ///
    /// # Errors
    ///
    /// A storage failure, or a harness that refuses the answer.
    pub fn respond(
        &self,
        facade: &EntityFacade,
        run_id: &str,
        request_ref: &str,
        decision: &Decision,
    ) -> Result<bool, Error> {
        let run = run_row(facade, run_id)?;
        let conversation_id = text_of(&run, "conversationId").unwrap_or_default();
        let live = self.live_of(&conversation_id).filter(|live| {
            lock(&live.state)
                .target
                .as_ref()
                .is_some_and(|target| target.run_id == run_id)
        });
        let Some(live) = live else {
            if let Some(mut row) = mirror::approval_row(facade, run_id, request_ref)? {
                row.set("notResumable", Value::string("Y"));
                row.update(facade)?;
            }
            return Ok(false);
        };
        live.session()
            .as_mut()
            .ok_or_else(|| Error::new("the session is stopped"))?
            .respond(request_ref, decision)
            .map_err(|err| Error::new(err.to_string()))?;
        in_tx(facade, RUN, || {
            let mut run = facade
                .find(RUN)?
                .eq("agentRunId", Value::string(run_id))
                .for_update(true)
                .disable_authz()
                .one()?
                .ok_or_else(|| Error::new("the run is missing"))?;
            let open = facade
                .find(super::APPROVAL)?
                .eq("agentRunId", Value::string(run_id))
                .eq("statusId", Value::string("AgaPending"))
                .disable_authz()
                .count()?;
            if open == 0 && text_of(&run, "statusId").as_deref() == Some(super::INPUT_REQUIRED) {
                run.set("statusId", Value::string(super::WORKING));
                run.update(facade)?;
            }
            Ok(true)
        })
    }

    /// Roll the thread back (effect [`super::effects::ROLLBACK`]): write the work root back to the newest checkpoint
    /// at or before `ordinal`, then drop `turns` turns from the native thread. The files go first: a retry after a
    /// harness failure writes them again, which changes nothing.
    ///
    /// # Errors
    ///
    /// A Git or storage failure, a turn that runs, or a harness that cannot roll back.
    pub fn rollback(
        self: &Arc<Self>,
        facade: &EntityFacade,
        conversation_id: &str,
        turns: usize,
        ordinal: i64,
        run_ids: &[String],
    ) -> Result<(), Error> {
        let conversation = one(facade, CONVERSATION, "conversationId", conversation_id)?
            .ok_or_else(|| Error::new(format!("there is no thread {conversation_id}")))?;
        if let Some(root) = repo_root(facade, &conversation)? {
            let found = (0..=ordinal.max(0))
                .rev()
                .map(|n| checkpoint::ref_name(conversation_id, n))
                .find(|name| checkpoint::exists(&root, name));
            if let Some(name) = found {
                checkpoint::restore(&root, &name)?;
            }
            in_tx(facade, CHECKPOINT, || {
                for run_id in run_ids {
                    let rows = facade
                        .find(CHECKPOINT)?
                        .eq("runId", Value::string(run_id))
                        .disable_authz()
                        .list()?;
                    for row in rows.iter() {
                        let mut row = row.clone();
                        row.set("statusId", Value::string("AgcpRolledBack"));
                        row.update(facade)?;
                    }
                }
                Ok(())
            })?;
        }
        if turns == 0 {
            return Ok(());
        }
        let live = match self.live_of(conversation_id) {
            Some(live) => live,
            None => {
                // reach the native thread through a session opened on the thread's newest run
                let runs = facade
                    .find(RUN)?
                    .eq("conversationId", Value::string(conversation_id))
                    .order_by("runOrdinal", true)
                    .disable_authz()
                    .list()?;
                let run = runs
                    .iter()
                    .next()
                    .cloned()
                    .ok_or_else(|| Error::new("the thread has no run"))?;
                self.open(facade, &conversation, &run).map_err(|err| match err {
                    Opened::Refused(text) => Error::new(text),
                    Opened::Failed(err) => err,
                })?
            }
        };
        if lock(&live.state).target.is_some() {
            return Err(Error::new("a turn runs on the thread"));
        }
        let mut session = live.session();
        let result = session
            .as_mut()
            .ok_or_else(|| Error::new("the session is stopped"))?
            .rollback(turns)
            .map_err(|err| Error::new(err.to_string()));
        drop(session);
        result
    }

    /// Stop the thread's session; its native refs stay for the next one.
    pub fn stop_thread(&self, conversation_id: &str) {
        let live = lock(&self.live).remove(conversation_id);
        if let Some(live) = live {
            lock(&live.state).closed = true;
            if let Some(session) = live.session().take() {
                session.stop();
            }
        }
    }

    /// Stop every session (node shutdown).
    pub fn stop_all(&self) {
        let ids: Vec<String> = lock(&self.live).keys().cloned().collect();
        for id in ids {
            self.stop_thread(&id);
        }
    }

    fn open(
        self: &Arc<Self>,
        facade: &EntityFacade,
        conversation: &EntityValue,
        run: &EntityValue,
    ) -> Result<Arc<Live>, Opened> {
        let conversation_id = text_of(conversation, "conversationId").unwrap_or_default();
        let user_id = text_of(conversation, "userId").unwrap_or_default();
        let field = |name: &str| text_of(run, name).or_else(|| text_of(conversation, name));
        let instance_id =
            field("providerInstanceId").ok_or_else(|| Opened::Refused("the thread has no provider instance".into()))?;
        let instance = one(facade, PROVIDER, "providerInstanceId", &instance_id)
            .map_err(Opened::Failed)?
            .ok_or_else(|| Opened::Refused(format!("there is no provider instance {instance_id}")))?;
        if text_of(&instance, "enabled").as_deref() == Some("N") {
            return Err(Opened::Refused(format!("provider instance {instance_id} is off")));
        }
        let driver_id = text_of(&instance, "driverEnumId").unwrap_or_default();
        let driver =
            driver_of(&driver_id).ok_or_else(|| Opened::Refused(format!("there is no driver for {driver_id} yet")))?;
        let cwd = work_dir(facade, conversation)
            .map_err(Opened::Failed)?
            .ok_or_else(|| Opened::Refused("the thread has no work root".into()))?;
        prepare_worktree(facade, conversation)
            .map_err(|err| Opened::Refused(format!("workspace_preparation_failed: {err}")))?;
        let mut env = Vec::new();
        let account = facade
            .find(ACCOUNT)
            .and_then(|find| {
                find.eq("providerInstanceId", Value::string(&instance_id))
                    .eq("userId", Value::string(&user_id))
                    .disable_authz()
                    .one()
            })
            .map_err(Opened::Failed)?;
        let home = account
            .as_ref()
            .and_then(|account| text_of(account, "homePath"))
            .or_else(|| text_of(&instance, "homePath"));
        if let (Some(name), Some(home)) = (home_variable(&driver_id), home) {
            env.push((name.to_string(), home));
        }
        let rows = facade
            .find(PROVIDER_ENV)
            .and_then(|find| {
                find.eq("providerInstanceId", Value::string(&instance_id))
                    .disable_authz()
                    .list()
            })
            .map_err(Opened::Failed)?;
        for row in rows.iter() {
            // a value from a secret source waits for the secret store (07-Secrets)
            if text_of(row, "secretSourceId").is_some() {
                continue;
            }
            if let (Some(name), Some(value)) = (text_of(row, "envName"), text_of(row, "envValue")) {
                env.push((name, value));
            }
        }
        let now = now_millis();
        let (harness_thread_id, resume, session_id) = in_tx(facade, RUN, || {
            let mut thread = match field("harnessThreadId") {
                Some(id) => one(facade, HARNESS_THREAD, "harnessThreadId", &id)?
                    .filter(|row| text_of(row, "providerInstanceId").as_deref() == Some(instance_id.as_str())),
                None => None,
            };
            if thread.is_none() {
                let mut row = facade.make_value(HARNESS_THREAD)?;
                row.set_sequenced_id_primary(facade)?;
                row.set("conversationId", Value::string(&conversation_id));
                row.set("providerInstanceId", Value::string(&instance_id));
                row.set("statusId", Value::string("AghtNotLoaded"));
                row.create(facade)?;
                let mut conversation = one(facade, CONVERSATION, "conversationId", &conversation_id)?
                    .ok_or_else(|| Error::new("the thread is missing"))?;
                conversation.set(
                    "harnessThreadId",
                    Value::string(text_of(&row, "harnessThreadId").unwrap_or_default()),
                );
                conversation.update(facade)?;
                thread = Some(row);
            }
            let thread = thread.unwrap_or_else(|| unreachable!("made above"));
            let mut session = facade.make_value(SESSION)?;
            session.set_sequenced_id_primary(facade)?;
            session.set("providerInstanceId", Value::string(&instance_id));
            session.set("userId", Value::string(&user_id));
            session.set("cwd", Value::string(cwd.to_string_lossy()));
            session.set("statusId", Value::string("AghsStarting"));
            let node = super::recovery::node();
            if !node.is_empty() {
                session.set("hostInstanceId", Value::string(node));
            }
            session.set("startedDate", stamp(now));
            session.create(facade)?;
            Ok((
                text_of(&thread, "harnessThreadId").unwrap_or_default(),
                text_of(&thread, "nativeRef"),
                text_of(&session, "harnessSessionId").unwrap_or_default(),
            ))
        })
        .map_err(Opened::Failed)?;
        let open = OpenSession {
            session_id: session_id.clone(),
            program: text_of(&instance, "binaryPath").map(PathBuf::from),
            cwd,
            model: field("harnessModel"),
            mode: runtime_mode(
                field("runtimeModeEnumId").as_deref(),
                field("interactionModeEnumId").as_deref(),
            ),
            resume,
            env,
            launch_args: launch_args(text_of(&instance, "launchArgs").as_deref()),
            resume_at: None,
        };
        let opened = driver.open_session(open, &self.host);
        let session = match opened {
            Ok(session) => session,
            Err(err) => {
                let text = err.to_string();
                let _ = mark_session(facade, &session_id, "AghsError", Some(&text));
                // a full host or a harness that does not start: the effect tries again later
                return Err(Opened::Failed(Error::new(text)));
            }
        };
        let native = session.native_thread_ref().map(str::to_string);
        let capabilities = driver.capabilities();
        in_tx(facade, RUN, || {
            if let Some(mut row) = one(facade, SESSION, "harnessSessionId", &session_id)? {
                row.set("statusId", Value::string("AghsReady"));
                row.set("capabilitiesJson", Value::string(format!("{capabilities:?}")));
                row.set("lastSeenDate", stamp(now_millis()));
                row.update(facade)?;
            }
            if let Some(mut row) = one(facade, HARNESS_THREAD, "harnessThreadId", &harness_thread_id)? {
                row.set("harnessSessionId", Value::string(&session_id));
                row.set("statusId", Value::string("AghtIdle"));
                if let Some(native) = &native {
                    row.set("nativeRef", Value::string(native));
                }
                row.update(facade)?;
            }
            Ok(())
        })
        .map_err(Opened::Failed)?;
        let live = Arc::new(Live {
            conversation_id: conversation_id.clone(),
            user_id,
            harness_session_id: session_id,
            harness_thread_id,
            session: Mutex::new(Some(session)),
            state: Mutex::new(LiveState::default()),
            wanted: AtomicUsize::new(0),
        });
        lock(&self.live).insert(conversation_id, live.clone());
        let supervisor = Arc::clone(self);
        let pumped = live.clone();
        let facade = facade.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("agent-code-{}", live.harness_session_id))
            .spawn(move || supervisor.pump(&facade, &pumped));
        if let Err(err) = spawned {
            self.stop_thread(&live.conversation_id);
            return Err(Opened::Failed(Error::new(format!(
                "the pump thread did not start: {err}"
            ))));
        }
        Ok(live)
    }

    /// Read the session's events into the mirror until the process ends.
    fn pump(self: &Arc<Self>, facade: &EntityFacade, live: &Arc<Live>) {
        loop {
            // step aside while a command waits for the session: std's mutex is not fair, and this loop takes it again
            // at once
            while live.wanted.load(Ordering::Acquire) > 0 {
                std::thread::yield_now();
            }
            if lock(&live.state).closed {
                break;
            }
            let event = {
                let mut session = lock(&live.session);
                match session.as_mut() {
                    Some(session) => session.next_event(POLL),
                    None => break,
                }
            };
            let target = lock(&live.state).target.clone();
            let Some(event) = event else {
                self.check_unresponsive(facade, live);
                self.renew_lease(facade, live);
                continue;
            };
            let exited = matches!(event, HarnessEvent::Exited { .. });
            if let (HarnessEvent::TurnDone { .. }, Some(target)) = (&event, &target) {
                // before the run ends: a client that sees it ended can roll back to it
                if let Err(err) = checkpoint_after(facade, target) {
                    tracing::warn!(run_id = %target.run_id, error = %err, "no checkpoint after the turn");
                }
            }
            let mut ended = false;
            match &target {
                Some(target) => match mirror::apply(facade, target, &event) {
                    Ok(applied) => {
                        if applied.interrupt {
                            lock(&live.state).interrupt_at.get_or_insert_with(Instant::now);
                            if let Some(session) = live.session().as_mut() {
                                let _ = session.interrupt_turn();
                            }
                        }
                        ended = applied.ended.is_some();
                    }
                    Err(err) => {
                        tracing::warn!(run_id = %target.run_id, error = %err, "the mirror did not write an event")
                    }
                },
                None => {
                    if let HarnessEvent::Exited { code } = &event {
                        let text = code
                            .filter(|code| *code != 0)
                            .map(|code| format!("the harness exited with code {code}"));
                        let state = if code == &Some(0) { "AghsStopped" } else { "AghsError" };
                        let _ = mark_session(facade, &live.harness_session_id, state, text.as_deref());
                    }
                }
            }
            if ended {
                let released = {
                    let mut state = lock(&live.state);
                    let pair = state
                        .target
                        .as_ref()
                        .map(|t| t.run_id.clone())
                        .zip(state.lease_gen.take());
                    state.target = None;
                    state.lease_renewed = None;
                    state.interrupt_at = None;
                    pair
                };
                if let Some((run_id, lease_gen)) = released {
                    let _ = super::lease::release(facade, &run_id, &super::lease::local_owner(), lease_gen);
                }
            }
            if exited {
                lock(&live.state).closed = true;
                lock(&self.live).remove(&live.conversation_id);
                if let Some(session) = live.session().take() {
                    session.stop();
                }
            }
            if ended {
                self.note_end();
                self.start_next(facade, &live.conversation_id);
            } else {
                self.note_event();
            }
            if exited {
                break;
            }
        }
    }

    /// Start the thread's next queued run, unless a run is live or the queue is held.
    pub fn start_next(self: &Arc<Self>, facade: &EntityFacade, conversation_id: &str) {
        if self.active_run(conversation_id).is_some() {
            return;
        }
        match take_next(facade, conversation_id) {
            Ok(Some(run_id)) => {
                if let Err(err) = self.start_run(facade, &run_id) {
                    tracing::warn!(run_id, error = %err, "the next queued run did not start");
                }
            }
            Ok(None) => {}
            Err(err) => tracing::warn!(conversation_id, error = %err, "the queue was not read"),
        }
    }

    /// A harness that did not end the turn after an interrupt is killed; the run ends interrupted.
    fn check_unresponsive(self: &Arc<Self>, facade: &EntityFacade, live: &Arc<Live>) {
        let (target, asked) = {
            let state = lock(&live.state);
            (state.target.clone(), state.interrupt_at)
        };
        let (Some(target), Some(asked)) = (target, asked) else {
            return;
        };
        if asked.elapsed() < self.unresponsive_after {
            return;
        }
        tracing::warn!(run_id = %target.run_id, "the harness did not end the turn after an interrupt: killed");
        let _ = mirror::apply(
            facade,
            &target,
            &HarnessEvent::TurnDone {
                reason: TurnEnd::Interrupted,
                detail: Some("unresponsive".into()),
            },
        );
        let lease_gen = {
            let mut state = lock(&live.state);
            state.target = None;
            state.lease_renewed = None;
            state.interrupt_at = None;
            state.closed = true;
            state.lease_gen.take()
        };
        if let Some(lease_gen) = lease_gen {
            let _ = super::lease::release(facade, &target.run_id, &super::lease::local_owner(), lease_gen);
        }
        lock(&self.live).remove(&live.conversation_id);
        if let Some(session) = live.session().take() {
            session.stop();
        }
        let _ = mark_session(
            facade,
            &live.harness_session_id,
            "AghsStopped",
            Some("killed: unresponsive"),
        );
        self.note_end();
        self.start_next(facade, &live.conversation_id);
    }

    /// Renew the active harness run's lease every 15 s; if another worker took over, stop the stale turn.
    fn renew_lease(self: &Arc<Self>, facade: &EntityFacade, live: &Arc<Live>) {
        let renew_every = Duration::from_millis(u64::try_from(super::lease::RENEW_MS).unwrap_or(15_000));
        let (run_id, lease_gen) = {
            let state = lock(&live.state);
            let (Some(target), Some(gen)) = (&state.target, state.lease_gen) else {
                return;
            };
            if state.lease_renewed.is_some_and(|t| t.elapsed() < renew_every) {
                return;
            }
            (target.run_id.clone(), gen)
        };
        let owner = super::lease::local_owner();
        match super::lease::renew(
            facade,
            &run_id,
            &owner,
            lease_gen,
            super::lease::DEFAULT_LEASE_MS,
            moqui_core::cluster::db_now(facade),
        ) {
            Ok(true) => {
                lock(&live.state).lease_renewed = Some(Instant::now());
            }
            Ok(false) => {
                tracing::warn!(run_id = %run_id, lease_gen, "harness run lease lost: stopping stale turn");
                {
                    let mut state = lock(&live.state);
                    state.target = None;
                    state.lease_gen = None;
                    state.lease_renewed = None;
                    state.interrupt_at = None;
                    state.closed = true;
                }
                lock(&self.live).remove(&live.conversation_id);
                if let Some(session) = live.session().take() {
                    session.stop();
                }
            }
            Err(err) => {
                tracing::warn!(run_id = %run_id, error = %err, "harness run lease renewal failed");
            }
        }
    }
}

enum Opened {
    /// The thread cannot run here: the run fails.
    Refused(String),
    /// A failure that may pass: the effect tries again.
    Failed(Error),
}

fn mark_session(facade: &EntityFacade, session_id: &str, status: &str, error: Option<&str>) -> Result<(), Error> {
    in_tx(facade, SESSION, || {
        if let Some(mut row) = one(facade, SESSION, "harnessSessionId", session_id)? {
            row.set("statusId", Value::string(status));
            if matches!(status, "AghsStopped" | "AghsError") {
                row.set("endedDate", stamp(now_millis()));
            }
            if let Some(error) = error {
                row.set("lastError", Value::string(error));
            }
            row.update(facade)?;
        }
        Ok(())
    })
}

/// The work directory of a thread: its work root, else its project's root.
/// The thread's work root when it is a Git work tree: only those have checkpoints.
fn repo_root(facade: &EntityFacade, conversation: &EntityValue) -> Result<Option<PathBuf>, Error> {
    Ok(work_dir(facade, conversation)?.filter(|root| checkpoint::is_repo(root)))
}

/// Checkpoint `runOrdinal - 1`, the root before the run's turn, unless a turn before captured it. A failure is
/// logged: the turn does not wait on it.
fn checkpoint_before(facade: &EntityFacade, conversation: &EntityValue, run: &EntityValue) {
    let conversation_id = text_of(conversation, "conversationId").unwrap_or_default();
    let ordinal = int_of(run, "runOrdinal").unwrap_or(1) - 1;
    let root = match repo_root(facade, conversation) {
        Ok(Some(root)) => root,
        Ok(None) => return,
        Err(err) => {
            tracing::warn!(conversation_id, error = %err, "no work root for the checkpoint");
            return;
        }
    };
    let name = checkpoint::ref_name(&conversation_id, ordinal);
    if !checkpoint::exists(&root, &name) {
        if let Err(err) = checkpoint::capture(&root, &name) {
            tracing::warn!(conversation_id, error = %err, "no checkpoint before the turn");
        }
    }
}

/// Checkpoint the run's ordinal after its turn and store its `AgentCheckpoint` row.
fn checkpoint_after(facade: &EntityFacade, target: &RunTarget) -> Result<(), Error> {
    let conversation = one(facade, CONVERSATION, "conversationId", &target.conversation_id)?
        .ok_or_else(|| Error::new("the thread is missing"))?;
    let Some(root) = repo_root(facade, &conversation)? else {
        return Ok(());
    };
    let run = run_row(facade, &target.run_id)?;
    let ordinal = int_of(&run, "runOrdinal").unwrap_or(1);
    let name = checkpoint::ref_name(&target.conversation_id, ordinal);
    let base = checkpoint::ref_name(&target.conversation_id, ordinal - 1);
    let captured = checkpoint::capture(&root, &name)?;
    let stat = if checkpoint::exists(&root, &base) {
        checkpoint::stat(&root, &base, &name)?
    } else {
        checkpoint::Stat::default()
    };
    let now = now_millis();
    in_tx(facade, RUN, || {
        let mut row = facade.make_value(CHECKPOINT)?;
        row.set_sequenced_id_primary(facade)?;
        let id = text_of(&row, "checkpointId").unwrap_or_default();
        row.set("conversationId", Value::string(&target.conversation_id));
        row.set("runId", Value::string(&target.run_id));
        if let Some(work_root) = text_of(&conversation, "workRootId") {
            row.set("workRootId", Value::string(work_root));
        }
        row.set("gitRef", Value::string(&name));
        row.set("treeHash", Value::string(&captured.tree));
        row.set("baselineRef", Value::string(&base));
        row.set("statusId", Value::string("AgcpReady"));
        row.set("filesTotal", Value::I64(stat.files));
        row.set("additions", Value::I64(stat.additions));
        row.set("deletions", Value::I64(stat.deletions));
        row.set("capturedDate", stamp(now));
        row.create(facade)?;
        let mut run = run_row(facade, &target.run_id)?;
        run.set("checkpointId", Value::string(id));
        run.update(facade)
    })
}

/// Make the thread's worktree when its work root is one and the worktree is not there yet.
fn prepare_worktree(facade: &EntityFacade, conversation: &EntityValue) -> Result<(), Error> {
    let Some(id) = text_of(conversation, "workRootId") else {
        return Ok(());
    };
    let Some(work_root) = one(facade, WORK_ROOT, "workRootId", &id)? else {
        return Ok(());
    };
    if text_of(&work_root, "kindEnumId").as_deref() != Some("AgwkWorktree") {
        return Ok(());
    }
    let project_id = text_of(&work_root, "projectId").unwrap_or_default();
    let root = one(facade, PROJECT, "projectId", &project_id)?
        .and_then(|project| text_of(&project, "rootLocation"))
        .ok_or_else(|| Error::new(format!("project {project_id} has no root")))?;
    let location = text_of(&work_root, "location").unwrap_or_default();
    let branch = text_of(&work_root, "branch").unwrap_or_default();
    let base_ref = text_of(&work_root, "baseRef").unwrap_or_else(|| "HEAD".into());
    crate::worktree::ensure(Path::new(&root), Path::new(&location), &branch, &base_ref)
}

fn work_dir(facade: &EntityFacade, conversation: &EntityValue) -> Result<Option<PathBuf>, Error> {
    crate::workroot::work_dir(facade, conversation)
}

/// End a run whose turn never reached a live session.
fn end_without_turn(facade: &EntityFacade, run: &EntityValue, detail: &str) -> Result<(), Error> {
    let run_id = text_of(run, "agentRunId").unwrap_or_default();
    let target = RunTarget {
        run_id: run_id.clone(),
        conversation_id: text_of(run, "conversationId").unwrap_or_default(),
        user_id: text_of(run, "userId").unwrap_or_default(),
        harness_thread_id: text_of(run, "harnessThreadId").unwrap_or_default(),
        attempt_seq: int_of(run, "attempt").unwrap_or(0),
        ..RunTarget::default()
    };
    let status = text_of(run, "statusId").unwrap_or_default();
    if status == QUEUED {
        // a queued run has not begun: it is cancelled, not interrupted
        return in_tx(facade, RUN, || {
            let mut row = run_row(facade, &run_id)?;
            row.set("statusId", Value::string(super::CANCELED));
            row.set("endedDate", stamp(now_millis()));
            row.set("statusReason", Value::string(detail));
            row.update(facade)
        });
    }
    mirror::apply(
        facade,
        &target,
        &HarnessEvent::TurnDone {
            reason: TurnEnd::Interrupted,
            detail: Some(detail.into()),
        },
    )
    .map(|_| ())
}

#[cfg(all(test, unix))]
#[path = "supervisor_tests.rs"]
mod tests;
