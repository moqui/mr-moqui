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
//! Runs that wait on something outside them (docs/ai/Assist.md "Long waits"): a tool whose call is still waiting when its
//! time in place is over (a command in a terminal) pauses its run ([`PauseKind::Wait`]), which holds no worker and no
//! lease, and this watcher ends the pause: when the tool says the wait is over ([`AgentTool::waited`]), when what it
//! waited on is gone, when the longest wait has passed (`limits@long-wait-seconds`), or when the user wrote. The input it
//! gives the call says which, and the tool's resume reads the rest itself, so nothing of an output is stored here.
//!
//! One thread looks at every waiting run of this node about once a second, logged in as the run's user with what they
//! turned off; it ends when none waits. A look that fails ends nothing: it is made again, less often. The recovery sweep
//! arms the runs that wait in the database ([`sweep`]), so a wait goes on after a restart. In a cluster each node looks,
//! and the one that has what the run waits on ends the wait, or any once none did for a while.
//!
//! A question to the user's page is a pause of the same kind ([`PauseKind::Page`], `tools/page.rs`): it goes out as an
//! event when the pause commits, the tab's answer ends it ([`answered`]), on whichever node takes it, and the watcher only
//! ends it when none came in [`PAGE_WAIT`].
//!
//! A manager that waits for its workers ([`PauseKind::Worker`], [`super::tasks`]) waits on rows of the database, so any
//! node ends it, on every surface and however long it takes: at once when a worker's end is committed ([`tasks_moved`]),
//! and the watcher sees to one that was missed. It may wait in no call at all: a manager that answered while its tasks
//! are open.
//!
//! An agent that waits for a change of what it watches ([`PauseKind::Watch`], [`crate::agent_watch`]) waits on rows too: at
//! once when a change is recorded ([`watch_moved`]), until the time its key says.
//!
//! `pauseRef` is the tool's own key of the wait, `@`, and when it began (epoch milliseconds).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use moqui_core::context::{AgentOrigin, ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use super::context::TurnContext;
use super::{engine, facade_of, narrow, now_millis, quietly, step, tasks, EventSink, RunRow, RunState, RUN};
use crate::agent_watch::Waited as Came;
use crate::text_of;
use crate::tools::live::LiveLine;
use crate::tools::{self, AgentTool, Pause, PauseKind, Waited};

/// How long the user's page has to answer.
pub(crate) const PAGE_WAIT: Duration = Duration::from_millis(if cfg!(test) { 4000 } else { 10_000 });
/// How often a waiting run is looked at.
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 1000 });
/// A look that took long is followed by this many times its time, so one wait never keeps the thread busy.
const REST: u32 = 10;
/// The longest rest after a slow look or a failed one.
const REST_MAX: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });
/// How often a manager that waits for its workers is looked at: their ends wake it.
const TASKS_LOOK: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 5000 });
/// In a cluster, how long past the longest wait a node that does not have what the run waits on ends it.
const ELSEWHERE: Duration = Duration::from_secs(120);
/// What a run waits on is gone once it was not found this many times in a row.
const MISSES: u32 = 5;
/// A run armed this lately is not let go for not being among the waiting ones the sweep read.
const FRESH: Duration = Duration::from_secs(10);

/// The runs of this node that wait, and whether the watcher runs.
#[derive(Default)]
pub(crate) struct Waits(Mutex<State>);

#[cfg(test)]
impl Waits {
    pub(super) fn has(&self, run_id: &str) -> bool {
        lock(&self.0).waiting.contains_key(run_id)
    }
}

#[derive(Default)]
struct State {
    waiting: HashMap<String, Waiting>,
    watched: bool,
}

struct Waiting {
    reference: String,
    armed: Instant,
    next: Instant,
    /// This node found what the run waits on.
    seen: bool,
    misses: u32,
    /// Looks in a row that could not be made.
    failures: u32,
    /// Its call, read at the first look.
    call: Option<Call>,
}

struct Call {
    username: String,
    tool: Arc<dyn AgentTool>,
    args: Json,
    live: LiveLine,
}

/// The longest wait, from the conf; none when it is off.
fn longest(factory: &ExecutionContextFactory) -> Option<Duration> {
    let seconds = crate::facade(factory).conf().limits.long_wait_seconds;
    (seconds > 0).then(|| Duration::from_secs(u64::from(seconds)))
}

/// The pause of a call that still waits on what `key` names (the tool's own words, no `@`), for a run a user can watch:
/// the drawer's and the terminal client's. `None` elsewhere, where the tool answers that it still runs.
pub fn pause(ctx: &TurnContext<'_>, key: &str) -> Option<Pause> {
    ctx.run?;
    longest(ctx.events.factory()?.as_ref())?;
    narrow::narrows(ctx.surface).then(|| Pause {
        kind: PauseKind::Wait,
        reference: format!("{key}@{}", now_millis()),
        expires: None,
        event: None,
    })
}

/// The pause of a call that asks the user's page (`key` as the tool names it, no `@`): the event `event_type` carries
/// `payload` to the tab once the pause is committed, with the pause's reference as its `requestId`.
pub fn ask_page(key: &str, event_type: &str, mut payload: Json) -> Pause {
    let reference = format!("{key}@{}", now_millis());
    payload["requestId"] = json!(reference);
    Pause {
        kind: PauseKind::Page,
        reference,
        expires: None,
        event: Some((event_type.to_string(), payload)),
    }
}

/// The pause of a run until what `until` names has come of its tasks.
pub(crate) fn for_tasks(until: &tasks::Until, event: Option<(String, Json)>) -> Pause {
    Pause {
        kind: PauseKind::Worker,
        reference: format!("{}@{}", until.key(), now_millis()),
        expires: None,
        event,
    }
}

/// Whether what the run waits for of its tasks has come, so that it goes on in a moment.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(crate) fn tasks_over(facade: &EntityFacade, run: &super::RunRow) -> Result<bool, Error> {
    let reference = run.pause_ref.as_deref().unwrap_or_default();
    Ok(waits_for_tasks(run) && tasks::wait_over(facade, &run.run_id, parts(reference).0)?)
}

/// Something came of a task of `run_id`: the run goes on when that is what it waits for. A failure is logged, and the
/// watcher looks again.
pub(crate) fn tasks_moved(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, run_id: &str) {
    let went = quietly(|| -> Result<(), Error> {
        let Some(run) = super::load_run(facade, run_id)?.filter(waits_for_tasks) else {
            return Ok(());
        };
        let reference = run.pause_ref.clone().unwrap_or_default();
        if tasks::wait_over(facade, run_id, parts(&reference).0)?
            && end(facade, run_id, &reference, Why::Over, &Json::Null)? != End::Not
        {
            super::resume_paused(factory, facade, run_id)?;
        }
        Ok(())
    });
    match went {
        Ok(()) => {}
        // another end woke it at the same moment
        Err(error) if super::is_lease_lost(&error) => tracing::debug!("run {run_id} went on already: {error}"),
        Err(error) => tracing::error!("run {run_id} was not woken by its worker, so the watcher will: {error}"),
    }
}

fn waits_for_tasks(run: &RunRow) -> bool {
    run.state.is_paused() && run.pause_kind == Some(PauseKind::Worker)
}

/// The pause of a run until something its conversation watches changed, or `until` (epoch milliseconds) came. The sweep, which
/// fails a run whose pause expired, is left out of it: the wait ends by itself.
pub(crate) fn for_watch(until: i64) -> Pause {
    Pause {
        kind: PauseKind::Watch,
        reference: format!("{until}@{}", now_millis()),
        expires: None,
        event: None,
    }
}

/// When a wait for a change is over at the latest.
fn watch_until(reference: &str) -> i64 {
    parts(reference).0.parse().unwrap_or(0)
}

/// Something that `conversation_id` watches changed: its run goes on when it waits for that. A failure is logged, and the
/// watcher looks again.
pub(crate) fn watch_moved(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, conversation_id: &str) {
    let went = quietly(|| -> Result<(), Error> {
        let conversation = facade
            .find(super::CONVERSATION)?
            .eq("conversationId", Value::string(conversation_id))
            .disable_authz()
            .one()?;
        let Some(run_id) = conversation.and_then(|row| text_of(&row, "activeRunId")) else {
            return Ok(());
        };
        let run = super::load_run(facade, &run_id)?;
        let Some(run) = run.filter(|run| run.state.is_paused() && run.pause_kind == Some(PauseKind::Watch)) else {
            return Ok(());
        };
        let reference = run.pause_ref.clone().unwrap_or_default();
        if end(facade, &run_id, &reference, Why::Over, &Json::Null)? != End::Not {
            super::resume_paused(factory, facade, &run_id)?;
        }
        Ok(())
    });
    match went {
        Ok(()) => {}
        Err(error) if super::is_lease_lost(&error) => tracing::debug!("{conversation_id} went on already: {error}"),
        Err(error) => tracing::error!("{conversation_id} was not woken by a change, so the watcher will: {error}"),
    }
}

/// The user's page answered what `reference` asked for `run_id`: the run goes on with `found`. False when it waits for it
/// no more: it was answered, the user wrote, the time was over, or the run ended.
pub(crate) fn answered(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    run_id: &str,
    reference: &str,
    found: &Json,
) -> Result<bool, Error> {
    let end = end(facade, run_id, reference, Why::Over, found)?;
    if end != End::Not {
        super::resume_paused(factory, facade, run_id)?;
    }
    Ok(end == End::Now)
}

/// A `pauseRef` in its parts: the tool's key, and when the wait began.
pub(crate) fn parts(reference: &str) -> (&str, i64) {
    match reference.rsplit_once('@') {
        Some((key, began)) => (key, began.parse().unwrap_or(0)),
        None => (reference, 0),
    }
}

/// How a wait ended, as the input of the paused call says it.
#[derive(Clone, Debug, PartialEq)]
pub struct Ended {
    /// The tool's key of the wait.
    pub key: String,
    pub why: Why,
    /// The seconds since it began.
    pub seconds: u64,
    /// What [`Waited::Over`] gave.
    pub found: Json,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// What it waited for came.
    Over,
    /// The longest wait passed.
    Time,
    /// The user wrote.
    Message,
    /// What it waited on is gone.
    Lost,
}

impl Why {
    const ALL: [(Why, &'static str); 4] = [
        (Why::Over, "over"),
        (Why::Time, "time"),
        (Why::Message, "message"),
        (Why::Lost, "lost"),
    ];

    fn code(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(why, _)| *why == self)
            .map_or("over", |(_, code)| code)
    }
}

impl Ended {
    /// The end of a wait in what a paused call resumes with; `None` for another input (an approval's decision).
    pub fn of(input: &tools::ToolInput) -> Option<Self> {
        let data = input.data.as_ref().filter(|_| input.kind == "wait")?;
        let code = data.get("why")?.as_str()?;
        Some(Self {
            key: data.get("wait")?.as_str()?.to_string(),
            why: Why::ALL.iter().find(|(_, known)| *known == code)?.0,
            seconds: data.get("seconds").and_then(Json::as_u64).unwrap_or(0),
            found: data.get("found").cloned().unwrap_or(Json::Null),
        })
    }
}

/// What [`end`] came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// The run waits on it no more.
    Not,
    /// It ended before, and the run has not gone on yet.
    Before,
    Now,
}

/// End the wait of `run` that `reference` names, when the run still waits on it, with why and what was found: the input
/// is stored once, in the transaction that reads the run's row.
fn end(facade: &EntityFacade, run_id: &str, reference: &str, why: Why, found: &Json) -> Result<End, Error> {
    super::in_tx(facade, || {
        let row = facade
            .find(RUN)?
            .eq("agentRunId", Value::string(run_id))
            .for_update(true)
            .disable_authz()
            .one()?;
        let Some(run) = row.as_ref().map(RunRow::of).filter(|run| waits_on(run, reference)) else {
            return Ok(End::Not);
        };
        if step::open_inputs(facade, run_id)?
            .iter()
            .any(|input| input.kind == "wait")
        {
            return Ok(End::Before);
        }
        let (key, began) = parts(reference);
        let data = json!({"wait": key, "why": why.code(), "found": found,
            "seconds": (now_millis() - began).max(0) / 1000});
        super::add_input(facade, run_id, &run.user_id, "AgikWait", "", Some(&data), None)?;
        Ok(End::Now)
    })
}

fn waits_on(run: &RunRow, reference: &str) -> bool {
    run.state.is_paused()
        && run.pause_kind.is_some_and(PauseKind::goes_on_alone)
        && run.pause_ref.as_deref() == Some(reference)
}

/// A run that just paused, in the transaction that paused it: a message its user sent while the tool waited in place, or
/// while its approval was open, ends the wait as one sent now does, and so does a worker that ended before its manager
/// waited for it. The watcher resumes it.
pub(super) fn paused(facade: &EntityFacade, run: &RunRow) -> Result<(), Error> {
    if step::open_inputs(facade, &run.run_id)?.iter().any(ends_wait) {
        return end_for_message(facade, run);
    }
    if let Some(reference) = run.pause_ref.as_ref().filter(|_| waits_for_tasks(run)) {
        if tasks::wait_over(facade, &run.run_id, parts(reference).0)? {
            end(facade, &run.run_id, reference, Why::Over, &Json::Null)?;
        }
    }
    // a change recorded as it paused
    if let Some(reference) = run
        .pause_ref
        .as_ref()
        .filter(|_| run.pause_kind == Some(PauseKind::Watch))
    {
        if crate::agent_watch::waited(facade, &run.conversation_id)? == Came::News {
            end(facade, &run.run_id, reference, Why::Over, &Json::Null)?;
        }
    }
    Ok(())
}

/// A run about to go on that still waits: the user wrote, so its wait is over with that, and the message is read after
/// the call's result. A wait that ended is left as it is.
pub(super) fn end_for_message(facade: &EntityFacade, run: &RunRow) -> Result<(), Error> {
    match &run.pause_ref {
        Some(reference) if run.pause_kind.is_some_and(PauseKind::goes_on_alone) => {
            end(facade, &run.run_id, reference, Why::Message, &Json::Null).map(|_| ())
        }
        _ => Ok(()),
    }
}

/// Look at `run_id`, which just paused on `reference`, from now on.
pub(crate) fn arm(factory: &Arc<ExecutionContextFactory>, run_id: &str, reference: &str) {
    let engine = engine(factory);
    let mut state = lock(&engine.waits().0);
    let now = Instant::now();
    let known = state
        .waiting
        .get(run_id)
        .is_some_and(|known| known.reference == reference);
    if !known {
        state.waiting.insert(
            run_id.to_string(),
            Waiting {
                reference: reference.to_string(),
                armed: now,
                next: now,
                seen: false,
                misses: 0,
                failures: 0,
                call: None,
            },
        );
    }
    if state.watched {
        return;
    }
    let weak = Arc::downgrade(factory);
    match factory.spawn_background("moqui-agent-waits", move || watch(&weak)) {
        Ok(()) => state.watched = true,
        Err(error) => tracing::error!("the watcher of waiting agent runs did not start: {error}"),
    }
}

/// Arm the runs that wait in the database and let go of those that no longer do, at start and on the recovery sweep.
pub(crate) fn sweep(factory: &Arc<ExecutionContextFactory>) {
    let alone = || {
        let kinds = PauseKind::ALL.into_iter().filter(|kind| kind.goes_on_alone());
        kinds.map(|kind| Value::string(kind.enum_id())).collect()
    };
    let waiting = facade_of(factory).and_then(|facade| {
        quietly(|| {
            super::lease::every_run(&facade, |find| {
                find.eq("statusId", Value::string(RunState::InputRequired.status_id()))
                    .condition(Condition::is_in("pauseKindEnumId", alone()))
                    .condition(Condition::is_null("externalHarnessId"))
                    .condition(Condition::is_null("durableJobRunId"))
            })
        })
    });
    let runs = match waiting {
        Ok(runs) => runs,
        Err(error) => {
            tracing::error!("the waiting agent runs could not be read: {error}");
            return;
        }
    };
    lock(&engine(factory).waits().0)
        .waiting
        .retain(|run_id, waiting| waiting.armed.elapsed() < FRESH || runs.iter().any(|run| run.run_id == *run_id));
    for run in runs {
        if let Some(reference) = &run.pause_ref {
            arm(factory, &run.run_id, reference);
        }
    }
}

/// Arm waits with nobody to look at them.
#[cfg(test)]
pub(super) fn unwatched(factory: &ExecutionContextFactory) {
    lock(&engine(factory).waits().0).watched = true;
}

/// Let go of every waiting run without a word, as a server that stops does.
#[cfg(test)]
pub(super) fn forget_all(factory: &ExecutionContextFactory) {
    lock(&engine(factory).waits().0).waiting.clear();
}

/// The run of the watcher, which says when it is over however it ended, so the next [`arm`] starts one again.
struct Watching {
    factory: Weak<ExecutionContextFactory>,
    over: bool,
}

impl Drop for Watching {
    fn drop(&mut self) {
        if let Some(factory) = self.factory.upgrade().filter(|_| !self.over) {
            lock(&engine(&factory).waits().0).watched = false;
        }
    }
}

/// The watcher: each run that is due looked at in turn, until none waits or the server stops. A look that fails, or
/// panics, is made again later and changes nothing for the other runs.
fn watch(weak: &Weak<ExecutionContextFactory>) {
    let mut watching = Watching {
        factory: Weak::clone(weak),
        over: false,
    };
    while let Some(factory) = ExecutionContextFactory::sleep_while_running(weak, LOOK / 4) {
        let engine = engine(&factory);
        let due: Vec<(String, Waiting)> = {
            let mut state = lock(&engine.waits().0);
            if state.waiting.is_empty() {
                (state.watched, watching.over) = (false, true);
                return;
            }
            let now = Instant::now();
            let ids: Vec<String> = state
                .waiting
                .iter()
                .filter(|(_, waiting)| waiting.next <= now)
                .map(|(run_id, _)| run_id.clone())
                .collect();
            ids.into_iter()
                .filter_map(|run_id| state.waiting.remove_entry(&run_id))
                .collect()
        };
        for (run_id, mut waiting) in due {
            if factory.is_shutting_down() {
                return;
            }
            let began = Instant::now();
            let looked =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| look(&factory, &run_id, &mut waiting)))
                    .unwrap_or_else(|_| Err(Error::new("the look failed unexpectedly")));
            let next = looked.unwrap_or_else(|error| Some(waiting.failed(&run_id, error.message())));
            if let Some(next) = next {
                waiting.next = Instant::now() + next.max((began.elapsed() * REST).min(REST_MAX));
                // one armed again meanwhile is newer
                lock(&engine.waits().0).waiting.entry(run_id).or_insert(waiting);
            }
        }
    }
}

impl Waiting {
    /// A look that could not be made says nothing of the wait: how long until the next, longer each time.
    fn failed(&mut self, run_id: &str, why: &str) -> Duration {
        if self.failures == 0 {
            tracing::warn!("what agent run {run_id} waits on could not be looked at, so it is tried again: {why}");
        }
        self.failures += 1;
        (LOOK * (1 << self.failures.min(5))).min(REST_MAX)
    }
}

/// One look at a run that waits: whether its user wrote or stopped it, then what its tool says, asked as the run's user.
/// How long until the next; `None` when this node looks no more (the run went on, or another node has what it waits on).
fn look(
    factory: &Arc<ExecutionContextFactory>,
    run_id: &str,
    waiting: &mut Waiting,
) -> Result<Option<Duration>, Error> {
    let context = factory.new_context();
    let _entered = context.enter();
    let facade = facade_of(factory)?;
    let reference = waiting.reference.clone();
    let go_on = |why: Why, found: &Json| -> Result<Option<Duration>, Error> {
        quietly(|| {
            if end(&facade, run_id, &reference, why, found)? != End::Not {
                super::resume_paused(factory, &facade, run_id)?;
            }
            Ok(None)
        })
    };
    let Some(run) = quietly(|| super::load_run(&facade, run_id))?.filter(|run| waits_on(run, &reference)) else {
        return Ok(None);
    };
    if run.cancel_requested {
        super::cancel_run(factory, run_id, None)?;
        return Ok(None);
    }
    // one that ended already is the input to go on with
    if quietly(|| step::open_inputs(&facade, run_id))?.iter().any(ends_wait) {
        return go_on(Why::Message, &Json::Null);
    }
    if run.pause_kind == Some(PauseKind::Page) {
        let waited = Duration::from_millis(u64::try_from(now_millis() - parts(&reference).1).unwrap_or(0));
        return match PAGE_WAIT.checked_sub(waited) {
            Some(left) if !left.is_zero() => Ok(Some(left.min(LOOK))),
            _ => go_on(Why::Time, &Json::Null),
        };
    }
    if run.pause_kind == Some(PauseKind::Worker) {
        return if quietly(|| tasks::wait_over(&facade, run_id, parts(&reference).0))? {
            go_on(Why::Over, &Json::Null)
        } else {
            Ok(Some(TASKS_LOOK))
        };
    }
    if run.pause_kind == Some(PauseKind::Watch) {
        match quietly(|| crate::agent_watch::waited(&facade, &run.conversation_id))? {
            Came::News => return go_on(Why::Over, &Json::Null),
            // its user or an administrator ended what it watches
            Came::Over => return go_on(Why::Lost, &Json::Null),
            Came::Nothing => {}
        }
        let left = u64::try_from(watch_until(&reference) - now_millis()).unwrap_or(0);
        return match left {
            0 => go_on(Why::Time, &Json::Null),
            left => Ok(Some(Duration::from_millis(left).min(TASKS_LOOK))),
        };
    }
    if waiting.call.is_none() {
        waiting.call = Some(quietly(|| read_call(factory, &facade, &run))?);
    }
    let Some(call) = &mut waiting.call else {
        return Ok(None);
    };
    quietly(|| moqui_core::user::internal_login_user(&call.username)).map_err(Error::from)?;
    let withheld = narrow::for_run(&run)?;
    let mesh_session = quietly(|| moqui_core::service::mesh_admin::run_mark(&facade, run_id));
    ExecutionContext::with_current(|ec| {
        ec.set_agent_origin(Some(AgentOrigin {
            mesh_session,
            floor_scope: run.narrow_scope.clone(),
            agent_id: run.agent_id.clone(),
            run_id: Some(run_id.to_string()),
            withheld,
        }));
    });
    let (key, began) = parts(&reference);
    let found = call.tool.waited(&call.args, key);
    let waited = Duration::from_millis(u64::try_from(now_millis() - began).unwrap_or(0));
    let longest = longest(factory).unwrap_or_default();
    let late = waited >= longest;
    // the node that has what the run waits on ends the wait; another only once none did for a while after the longest
    let mine = waiting.seen || !moqui_core::cluster::has_live_peers(factory) || waited >= longest + ELSEWHERE;
    match found {
        Waited::Going(output) => {
            (waiting.seen, waiting.misses, waiting.failures) = (true, 0, 0);
            if late {
                return go_on(Why::Time, &Json::Null);
            }
            let mut sink = EventSink::new(factory, &facade, run_id, &run.user_id);
            call.live.show(&mut sink, &output);
            Ok(Some(LOOK))
        }
        Waited::Over(found) => go_on(Why::Over, &found),
        Waited::Gone => {
            (waiting.misses, waiting.failures) = (waiting.misses + 1, 0);
            if waiting.misses < MISSES {
                Ok(Some(LOOK))
            } else if mine {
                go_on(Why::Lost, &Json::Null)
            } else {
                // the sweep looks again
                Ok(None)
            }
        }
        Waited::Unknown(_) if late && mine => go_on(Why::Time, &Json::Null),
        Waited::Unknown(why) => Ok(Some(waiting.failed(run_id, &why))),
    }
}

/// Whether an open input ends a wait: its own end, or a message of the user's.
fn ends_wait(input: &step::OpenInput) -> bool {
    matches!(input.kind.as_str(), "wait" | "message")
}

/// The call `run` waits in, with its tool and arguments as the call ran.
fn read_call(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, run: &RunRow) -> Result<Call, Error> {
    let run_id = &run.run_id;
    let Some((tool_call_id, name, arguments)) = step::waiting_call(facade, run_id)? else {
        return Err(Error::new("it has no call that waits"));
    };
    let Some((tool, args)) = tools::registered_call(&name, &arguments) else {
        return Err(Error::new(format!("there is no tool {name} here")));
    };
    // what the user approved, which they may have edited
    let args = crate::approval::of_call(facade, run_id, &tool_call_id)?.map_or(args, |view| view.args);
    let redact_keys = crate::facade(factory).conf().content_log.redact_keys.clone();
    let user = facade
        .find("moqui.security.UserAccount")?
        .eq("userId", Value::string(run.acting_user()))
        .disable_authz()
        .one()?;
    Ok(Call {
        username: user
            .and_then(|row| text_of(&row, "username"))
            .unwrap_or_else(|| run.acting_user().to_string()),
        live: LiveLine::for_call(&tool_call_id, redact_keys),
        tool,
        args,
    })
}
