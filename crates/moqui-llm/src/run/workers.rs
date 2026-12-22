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

//! The runs of worker agents (docs/ai/Assist.md "Workers"; the tools are [`crate::tools::tasks`], the record
//! [`super::tasks`]): a manager's call starts a worker's run that names it, in a conversation of its own, and goes on. The
//! worker's end is recorded with the end of its run; what is done here comes after that is committed: a waiting manager is
//! woken, its clients are told, and the workers of a manager that ended are stopped.

use std::sync::Arc;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::tasks::{self, TaskStart};
use super::{load_run, quietly, AgentDef, RunLimits, RunState, StartRequest, Started, RUN};
use crate::approval::mode::{self, Mode};
use crate::text_of;

/// What the client message id of a manager's message to its worker begins with.
pub(crate) const FROM_MANAGER: &str = "task:";

/// What a manager's call asks of a worker: the task or one more message.
pub(crate) struct Ask<'a> {
    pub worker_id: &'a str,
    pub text: &'a str,
    /// The worker's conversation, for a message to a task that is there.
    pub conversation_id: Option<&'a str>,
    pub task: TaskStart,
}

/// Start a worker's run for the manager run `manager_id` as `ask` says: the requesting user's, on the manager's surface,
/// in a conversation of its own. One more message goes to the worker's run while it works. The call's id is the message's,
/// so a call made again after a crash starts nothing twice. A run that is itself a worker's starts none.
///
/// # Errors
///
/// The text to give the model: no manager run, a worker's run, or the start refused.
pub(crate) fn start(manager_id: &str, ask: &Ask<'_>, limits: RunLimits) -> Result<Started, String> {
    start_with_documents(manager_id, ask, limits, Vec::new())
}

pub(crate) fn start_with_documents(
    manager_id: &str,
    ask: &Ask<'_>,
    limits: RunLimits,
    attachments: Vec<Json>,
) -> Result<Started, String> {
    let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| "There is no server context to start the worker in.".to_string())?;
    let facade = factory
        .entity()
        .ok_or_else(|| "The database is not open.".to_string())?;
    let run = quietly(|| load_run(&facade, manager_id))
        .map_err(|error| format!("The run could not be read: {error}"))?
        .ok_or_else(|| "There is no such run.".to_string())?;
    // by its conversation too: a later turn there is a worker's run, whose own manager's rule its workers would lose
    let standing = quietly(|| super::model::Standing::of(&facade, &run)).map_err(|error| error.to_string())?;
    if standing.manager.is_some() {
        return Err("A worker's run calls no workers: answer with what you have, or say what is missing.".to_string());
    }
    // an Auto-approve manager's worker works in it too where its own agent has the mode, and is never wider
    // ([`mode::of_run`]); in Plan it is narrowed there
    let mode = quietly(|| -> Result<Option<Mode>, Error> {
        let has =
            AgentDef::load(&facade, ask.worker_id)?.is_some_and(|agent| mode::offered(&agent).contains(&Mode::Auto));
        Ok((has && ask.conversation_id.is_none() && mode::of_run(&facade, &run)? == Mode::Auto).then_some(Mode::Auto))
    })
    .map_err(|error| format!("The worker's mode could not be read: {error}"))?;
    let request = StartRequest {
        attachments,
        user_id: run.user_id.clone(),
        agent_id: ask.worker_id.to_string(),
        conversation_id: ask.conversation_id.map(str::to_string),
        client_message_id: Some(format!("{FROM_MANAGER}{}", ask.task.tool_call_id)),
        surface: run.surface,
        text: ask.text.to_string(),
        limits,
        parent_run_id: Some(manager_id.to_string()),
        mode,
        task: Some(ask.task.clone()),
        defer_submit: ask.task.held,
        ..StartRequest::default()
    };
    super::start_run(&factory, &request).map_err(|error| format!("The worker could not start: {error}"))
}

/// The conversation of a worker's manager, and whose it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Managed {
    pub conversation_id: String,
    pub user_id: String,
}

/// The conversation that gave the worker's conversation `conversation_id` its task: what is that conversation's own (the
/// worktree it works in) is read there by its workers, also in a later turn of the user's with one. `None` for a conversation
/// that is no worker's.
///
/// # Errors
///
/// Returns an error when the rows cannot be read, or the manager's run is gone: where it worked is not known then.
pub fn managed_by(facade: &EntityFacade, conversation_id: &str) -> Result<Option<Managed>, Error> {
    quietly(|| {
        let Some(parent) = super::model::manager_of(facade, conversation_id)? else {
            return Ok(None);
        };
        let manager = load_run(facade, &parent)?.ok_or_else(|| {
            Error::new("the conversation that gave this worker its task is gone, and with it where it worked")
        })?;
        Ok(Some(Managed {
            conversation_id: manager.conversation_id,
            user_id: manager.user_id,
        }))
    })
}

/// Stop the worker's run `run_id`; a failure is logged, and the recovery sweep stops it then ([`sweep`]).
pub(crate) fn stop(factory: &Arc<ExecutionContextFactory>, run_id: &str) {
    if let Err(error) = super::cancel_run(factory, run_id, None) {
        tracing::error!("worker run {run_id} was not stopped: {error}");
    }
}

/// A run ended: its workers still at work are canceled, each logged if it could not be.
pub(crate) fn cancel_children(factory: &Arc<ExecutionContextFactory>, run_id: &str) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let children = quietly(|| {
        facade
            .find(RUN)?
            .eq("parentRunId", Value::string(run_id))
            .disable_authz()
            .list()
    });
    let children = match children {
        Ok(rows) => rows.values().to_vec(),
        Err(error) => {
            tracing::error!("the workers of run {run_id} could not be read: {error}");
            return;
        }
    };
    for child in children {
        let child = super::RunRow::of(&child);
        if child.state.is_terminal() {
            continue;
        }
        stop(factory, &child.run_id);
    }
}

/// Stop the workers whose manager ended, or canceled their task, while nothing was there to stop them (the server stopped
/// between the two), on the recovery sweep. Each is handled by itself; a failure is logged.
pub(crate) fn sweep(factory: &Arc<ExecutionContextFactory>) {
    let orphans = super::facade_of(factory).and_then(|facade| {
        quietly(|| -> Result<Vec<String>, Error> {
            let open = [
                RunState::Submitted,
                RunState::Working,
                RunState::InputRequired,
                RunState::AuthRequired,
            ];
            let workers = super::lease::every_run(&facade, |find| {
                let open = open.iter().map(|state| Value::string(state.status_id())).collect();
                find.condition(Condition::is_not_null("parentRunId"))
                    .condition(Condition::is_in("statusId", open))
            })?;
            let mut orphans = Vec::new();
            for run_id in tasks::left_at_work(&facade, super::lease::SWEEP_MAX)? {
                // one told to stop does as soon as its step sees it; a paused one has no step
                let stops =
                    |run: &super::RunRow| run.state.is_terminal() || (run.cancel_requested && !run.state.is_paused());
                if load_run(&facade, &run_id)?.is_some_and(|run| !stops(&run)) {
                    orphans.push(run_id);
                }
            }
            for worker in workers {
                let manager = worker.parent_run_id.as_deref().unwrap_or_default();
                if load_run(&facade, manager)?.is_none_or(|run| run.state.is_terminal()) {
                    orphans.push(worker.run_id);
                }
            }
            Ok(orphans)
        })
    });
    match orphans {
        Ok(orphans) => {
            for run_id in orphans {
                stop(factory, &run_id);
            }
        }
        Err(error) => tracing::error!("the workers that were left at work could not be read: {error}"),
    }
}

/// Tell the clients of the manager run `manager_id` what became of a worker: a stored event of its stream, and a signal
/// to the user's tabs, which reaches them when another node works the manager too.
pub(crate) fn tell(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    manager_id: &str,
    event: &str,
    payload: &Json,
) {
    let Some(manager) = quietly(|| load_run(facade, manager_id)).ok().flatten() else {
        return;
    };
    let mut payload = payload.clone();
    payload["runId"] = json!(manager_id);
    let mut sink = super::EventSink::new(factory, facade, manager_id, &manager.user_id);
    sink.emit(event, payload.clone());
    if let Err(error) = quietly(|| sink.flush()) {
        tracing::debug!("the stream of manager run {manager_id} was not told of {event}: {error}");
    }
    payload["conversationId"] = json!(manager.conversation_id);
    payload["event"] = json!(event);
    super::events::send_signal(&Arc::downgrade(factory), &manager.user_id, &payload);
}

/// Do `work` once the transaction in place is committed, on a thread of its own (a resume claims a lease and queues a
/// step), or now when there is none.
fn once_committed(facade: &EntityFacade, what: &str, work: impl FnOnce() + Send + 'static) {
    match facade.transactions_for(RUN) {
        Ok(tx) if tx.in_transaction() => {
            let held = Arc::new(std::sync::Mutex::new(Some(work)));
            let later = Arc::clone(&held);
            let registered = tx.on_commit(move || {
                if let Some(work) = moqui_lib::sync::lock(&later).take() {
                    let _ = std::thread::Builder::new().name("agent-worker-end".into()).spawn(work);
                }
            });
            if registered.is_err() {
                tracing::warn!("{what} waits for the recovery sweep: the commit hook was refused");
            }
        }
        _ => work(),
    }
}

/// After the transaction that ended run `run_id` (a manager's or a worker's, `parent` its manager): its workers are
/// canceled and, for a worker, its manager goes on if it waits for that.
pub(crate) fn after_end(
    facade: &EntityFacade,
    factory: Option<Arc<ExecutionContextFactory>>,
    run_id: &str,
    parent: Option<String>,
) {
    let Some(factory) = factory else {
        return;
    };
    let run_id = run_id.to_string();
    once_committed(facade, "the end of a run", move || {
        cancel_children(&factory, &run_id);
        let (Some(parent), Some(facade)) = (parent, factory.entity()) else {
            return;
        };
        match quietly(|| tasks::of_child(&facade, &run_id)) {
            Ok(Some(task)) => tell(&factory, &facade, &parent, "worker.ended", &tasks::event(&task)),
            Ok(None) => {}
            Err(error) => tracing::error!("the task of worker run {run_id} could not be read: {error}"),
        }
        super::waits::tasks_moved(&factory, &facade, &parent);
    });
}

/// After the transaction that paused worker run `run_id` for the user: its manager's stream says so
/// (`worker.waiting`), so a drawer on the manager's conversation reads the worker's card there.
pub(crate) fn after_pause(
    facade: &EntityFacade,
    factory: Option<Arc<ExecutionContextFactory>>,
    run_id: &str,
    parent: String,
    pause_kind: &'static str,
) {
    let Some(factory) = factory else {
        return;
    };
    let run_id = run_id.to_string();
    once_committed(facade, "a worker's pause", move || {
        if let Some(facade) = factory.entity() {
            let payload = json!({"workerRunId": run_id, "pauseKind": pause_kind});
            tell(&factory, &facade, &parent, "worker.waiting", &payload);
        }
    });
}

/// After the transaction in which worker run `run_id` went on from a pause for its user: its manager's stream says so
/// (`worker.working`), as what it waited with is no card any more.
pub(crate) fn after_resume(
    facade: &EntityFacade,
    factory: Option<Arc<ExecutionContextFactory>>,
    run_id: &str,
    parent: String,
) {
    let Some(factory) = factory else {
        return;
    };
    let run_id = run_id.to_string();
    once_committed(facade, "a worker's resume", move || {
        if let Some(facade) = factory.entity() {
            tell(
                &factory,
                &facade,
                &parent,
                "worker.working",
                &json!({ "workerRunId": run_id }),
            );
        }
    });
}

/// What the worker's run `run` does now, for the cards open on its manager's conversation: live alone, as it is the next
/// call's in a moment. Nothing for a run that is no worker's.
pub(crate) fn does(factory: &ExecutionContextFactory, run: &super::RunRow, line: &str) {
    if let Some(manager_id) = &run.parent_run_id {
        let payload = json!({"workerRunId": run.run_id, "line": line});
        super::engine(factory)
            .hub()
            .push_live(manager_id, "worker.step", payload);
    }
}

/// The conversations of a manager's workers, for the cards of their approvals and questions in its conversation.
///
/// # Errors
///
/// The runs cannot be read.
pub(crate) fn worker_runs(facade: &EntityFacade, run_ids: &[Value]) -> Result<Vec<String>, Error> {
    if run_ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(facade
        .find(RUN)?
        .condition(moqui_db::sql::Condition::is_in("parentRunId", run_ids.to_vec()))
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter_map(|row| text_of(row, "agentRunId"))
        .collect())
}
