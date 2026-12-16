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
//! turned off; it ends when none waits. The recovery sweep arms the runs that wait in the database
//! ([`sweep`]), so a wait goes on after a restart. In a cluster each node looks, and only one that has seen what the run
//! waits on says it is gone.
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
use super::{engine, facade_of, narrow, now_millis, quietly, step, EventSink, RunRow, RunState, RUN};
use crate::text_of;
use crate::tools::live::LiveLine;
use crate::tools::{self, AgentTool, Pause, PauseKind, Waited};

/// How often a waiting run is looked at.
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 1000 });
/// A look that took long is followed by this many times its time, so one wait never keeps the thread busy.
const REST: u32 = 10;
/// What a run waits on is gone once it was not found this many times in a row.
const MISSES: u32 = 5;
/// A run armed this lately is not let go for not being among the waiting ones the sweep read.
const FRESH: Duration = Duration::from_secs(10);

/// The runs of this node that wait, and whether the watcher runs.
#[derive(Default)]
pub(crate) struct Waits(Mutex<State>);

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
    /// The longest wait has passed.
    late: bool,
    /// Its call, read at the first look.
    call: Option<Call>,
}

struct Call {
    run: RunRow,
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

/// A `pauseRef` in its parts: the tool's key, and when the wait began.
fn parts(reference: &str) -> (&str, i64) {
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
        let data = input.data.as_ref()?;
        let code = data.get("why")?.as_str()?;
        Some(Self {
            key: data.get("wait")?.as_str()?.to_string(),
            why: Why::ALL.iter().find(|(_, known)| *known == code)?.0,
            seconds: data.get("seconds").and_then(Json::as_u64).unwrap_or(0),
            found: data.get("found").cloned().unwrap_or(Json::Null),
        })
    }
}

/// End the wait of `run` that `reference` names, when the run still waits on it, with why and what was found: the input
/// is stored once, in the transaction that reads the run's row. False when the run waits on it no more.
fn end(facade: &EntityFacade, run_id: &str, reference: &str, why: Why, found: &Json) -> Result<bool, Error> {
    super::in_tx(facade, || {
        let row = facade
            .find(RUN)?
            .eq("runId", Value::string(run_id))
            .for_update(true)
            .disable_authz()
            .one()?;
        let Some(run) = row.as_ref().map(RunRow::of).filter(|run| waits_on(run, reference)) else {
            return Ok(false);
        };
        if step::open_inputs(facade, run_id)?
            .iter()
            .any(|input| input.kind == "remote")
        {
            return Ok(true);
        }
        let (key, began) = parts(reference);
        let data = json!({"wait": key, "why": why.code(), "found": found,
            "seconds": (now_millis() - began).max(0) / 1000});
        super::add_input(facade, run_id, &run.user_id, "AgikRemote", "", Some(&data), None)?;
        Ok(true)
    })
}

fn waits_on(run: &RunRow, reference: &str) -> bool {
    run.state.is_paused() && run.pause_kind == Some(PauseKind::Wait) && run.pause_ref.as_deref() == Some(reference)
}

/// A run about to go on that still waits: the user wrote, so its wait is over with that, and the message is read after
/// the call's result. A wait that ended is left as it is.
pub(super) fn end_for_message(facade: &EntityFacade, run: &RunRow) -> Result<(), Error> {
    match &run.pause_ref {
        Some(reference) if run.pause_kind == Some(PauseKind::Wait) => {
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
    if state
        .waiting
        .get(run_id)
        .is_some_and(|known| known.reference == reference)
    {
        return;
    }
    state.waiting.insert(
        run_id.to_string(),
        Waiting {
            reference: reference.to_string(),
            armed: now,
            next: now + LOOK,
            seen: false,
            misses: 0,
            late: false,
            call: None,
        },
    );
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
    let rows = facade_of(factory).and_then(|facade| {
        quietly(|| {
            facade
                .find(RUN)?
                .eq("statusId", Value::string(RunState::InputRequired.status_id()))
                .eq("pauseKindEnumId", Value::string(PauseKind::Wait.enum_id()))
                .condition(Condition::is_null("externalHarnessId"))
                .order_by("runId", false)
                .limit(super::lease::SWEEP_MAX)
                .disable_authz()
                .list()
        })
    });
    let runs: Vec<RunRow> = match rows {
        Ok(rows) => rows.values().iter().map(RunRow::of).collect(),
        Err(error) => {
            tracing::error!("the waiting agent runs could not be read: {error}");
            return;
        }
    };
    if i64::try_from(runs.len()).unwrap_or(i64::MAX) < super::lease::SWEEP_MAX {
        lock(&engine(factory).waits().0)
            .waiting
            .retain(|run_id, waiting| waiting.armed.elapsed() < FRESH || runs.iter().any(|run| run.run_id == *run_id));
    }
    for run in runs {
        if let Some(reference) = &run.pause_ref {
            arm(factory, &run.run_id, reference);
        }
    }
}

/// Let go of every waiting run without a word, as a server that stops does.
#[cfg(test)]
pub(super) fn forget_all(factory: &ExecutionContextFactory) {
    lock(&engine(factory).waits().0).waiting.clear();
}

/// The watcher: each run that is due looked at in turn, until none waits or the server stops.
fn watch(weak: &Weak<ExecutionContextFactory>) {
    while let Some(factory) = ExecutionContextFactory::sleep_while_running(weak, LOOK / 4) {
        let engine = engine(&factory);
        let due: Vec<(String, Waiting)> = {
            let mut state = lock(&engine.waits().0);
            if state.waiting.is_empty() {
                state.watched = false;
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
            // a tool that fails unexpectedly is one that found nothing
            let looked =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| find(&factory, &run_id, &mut waiting)))
                    .unwrap_or_else(|_| Ok(Waited::Gone("the look at it failed unexpectedly".to_string())))
                    .unwrap_or_else(|error| Waited::Gone(error.to_string()));
            let on = settle(&factory, &run_id, &mut waiting, looked).unwrap_or_else(|error| {
                tracing::error!("agent run {run_id} could not go on after its wait, so it is tried again: {error}");
                true
            });
            if on {
                waiting.next = Instant::now() + LOOK.max(began.elapsed() * REST);
                // one armed again meanwhile is newer
                lock(&engine.waits().0).waiting.entry(run_id).or_insert(waiting);
            }
        }
    }
}

/// What the run waits on has come to, asked of its tool as the run's user; the longest wait first. A run that waits no
/// more is over with nothing found, which [`settle`] lets go.
fn find(factory: &Arc<ExecutionContextFactory>, run_id: &str, waiting: &mut Waiting) -> Result<Waited, Error> {
    let context = factory.new_context();
    let _entered = context.enter();
    let facade = facade_of(factory)?;
    let (key, began) = parts(&waiting.reference);
    let waited = Duration::from_millis(u64::try_from(now_millis() - began).unwrap_or(0));
    waiting.late = longest(factory).is_none_or(|longest| waited >= longest);
    if waiting.late {
        return Ok(Waited::Over(Json::Null));
    }
    if waiting.call.is_none() {
        waiting.call = quietly(|| read_call(factory, &facade, run_id, &waiting.reference))?;
    }
    let Some(call) = &mut waiting.call else {
        return Ok(Waited::Over(Json::Null));
    };
    quietly(|| moqui_core::user::internal_login_user(&call.username)).map_err(Error::from)?;
    let withheld = narrow::for_run(&call.run)?;
    let mesh_session = quietly(|| moqui_core::service::mesh_admin::run_mark(&facade, run_id));
    ExecutionContext::with_current(|ec| {
        ec.set_agent_origin(Some(AgentOrigin {
            mesh_session,
            floor_scope: call.run.narrow_scope.clone(),
            agent_id: call.run.agent_id.clone(),
            run_id: Some(run_id.to_string()),
            withheld,
        }));
    });
    let found = call.tool.waited(&call.args, key);
    if let Waited::Going(output) = &found {
        let mut sink = EventSink::new(factory, &facade, run_id, &call.run.user_id);
        call.live.show(&mut sink, output);
    }
    Ok(found)
}

/// What a look found, done: the run goes on when its wait is over. Whether it waits on.
fn settle(
    factory: &Arc<ExecutionContextFactory>,
    run_id: &str,
    waiting: &mut Waiting,
    found: Waited,
) -> Result<bool, Error> {
    let (why, found) = match found {
        Waited::Going(_) => {
            (waiting.seen, waiting.misses) = (true, 0);
            return Ok(true);
        }
        Waited::Over(_) if waiting.late => (Why::Time, Json::Null),
        Waited::Over(found) => (Why::Over, found),
        Waited::Gone(text) => {
            waiting.misses += 1;
            if waiting.misses < MISSES {
                return Ok(true);
            }
            // another node may have it: this one looks again at the next sweep
            if !waiting.seen && moqui_core::cluster::has_live_peers(factory) {
                return Ok(false);
            }
            tracing::info!("what agent run {run_id} waits on is gone: {text}");
            (Why::Lost, json!(text))
        }
    };
    let context = factory.new_context();
    let _entered = context.enter();
    let facade = facade_of(factory)?;
    quietly(|| {
        if end(&facade, run_id, &waiting.reference, why, &found)? {
            super::resume_paused(factory, &facade, run_id)?;
        }
        Ok(false)
    })
}

/// The call run `run_id` waits in, with its tool and arguments as the call ran; `None` when it waits on `reference` no
/// more.
fn read_call(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    run_id: &str,
    reference: &str,
) -> Result<Option<Call>, Error> {
    let Some(run) = super::load_run(facade, run_id)?.filter(|run| waits_on(run, reference)) else {
        return Ok(None);
    };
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
    Ok(Some(Call {
        username: user
            .and_then(|row| text_of(&row, "username"))
            .unwrap_or_else(|| run.acting_user().to_string()),
        live: LiveLine::for_call(&tool_call_id, redact_keys),
        run,
        tool,
        args,
    }))
}
