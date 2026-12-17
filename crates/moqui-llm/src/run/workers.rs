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

//! The runs of worker agents (plans/archive/LLM-A2A-Assist2.md AS30; the tool is [`crate::tools::worker`]): a manager's call
//! starts a child run that names it, the child's end gives the manager its answer and its spend as the input of the
//! paused call, and a manager that ends ends its children.

use std::sync::Arc;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::{load_run, quietly, AgentDef, RunLimits, StartRequest, MESSAGE, PART, RUN};
use crate::approval::mode::{self, Mode};
use crate::text_of;

/// Start worker `worker_id`'s run for the manager run `parent_run_id` with `message`, within `limits`: the requesting
/// user's, on the manager's surface, in a conversation of its own. A run that is itself a worker's starts none.
///
/// # Errors
///
/// The text to give the model: no manager run, a worker's run, or the start refused.
pub(crate) fn start(parent_run_id: &str, worker_id: &str, message: &str, limits: RunLimits) -> Result<String, String> {
    let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| "There is no server context to start the worker in.".to_string())?;
    let facade = factory
        .entity()
        .ok_or_else(|| "The database is not open.".to_string())?;
    let manager = quietly(|| {
        facade
            .find(RUN)?
            .eq("agentRunId", Value::string(parent_run_id))
            .disable_authz()
            .one()
    })
    .map_err(|error| format!("The run could not be read: {error}"))?
    .ok_or_else(|| "There is no such run.".to_string())?;
    let run = super::RunRow::of(&manager);
    // by its conversation too: a later turn there is a worker's run, whose own manager's rule its workers would lose
    let standing = quietly(|| super::model::Standing::of(&facade, &run)).map_err(|error| error.to_string())?;
    if standing.manager.is_some() {
        return Err("A worker's run calls no workers: answer with what you have, or say what is missing.".to_string());
    }
    let _lifted = moqui_core::entity::fence::lift();
    // an Auto-approve manager's worker works in it too where its own agent has the mode, and is never wider
    // ([`mode::of_run`]); in Plan it is narrowed there
    let mode = quietly(|| -> Result<Option<Mode>, Error> {
        let has = AgentDef::load(&facade, worker_id)?.is_some_and(|agent| mode::offered(&agent).contains(&Mode::Auto));
        Ok((has && mode::of_run(&facade, &run)? == Mode::Auto).then_some(Mode::Auto))
    })
    .map_err(|error| format!("The worker's mode could not be read: {error}"))?;
    let request = StartRequest {
        user_id: run.user_id.clone(),
        agent_id: worker_id.to_string(),
        surface: run.surface,
        text: message.to_string(),
        limits,
        parent_run_id: Some(parent_run_id.to_string()),
        mode,
        ..StartRequest::default()
    };
    super::start_run(&factory, &request)
        .map(|started| started.run_id)
        .map_err(|error| format!("The worker could not start: {error}"))
}

/// The answer a worker's run left: its conversation's last assistant message's text.
fn answer_of(facade: &EntityFacade, conversation_id: &str) -> Result<String, Error> {
    let messages = facade
        .find(MESSAGE)?
        .eq("conversationId", Value::string(conversation_id))
        .eq("role", Value::string("assistant"))
        .order_by("messageSeq", true)
        .limit(1)
        .disable_authz()
        .list()?;
    let Some(message) = messages.values().first() else {
        return Ok(String::new());
    };
    let parts = facade
        .find(PART)?
        .eq(
            "agentMessageId",
            Value::string(text_of(message, "agentMessageId").unwrap_or_default()),
        )
        .eq("partKindEnumId", Value::string("AgpkText"))
        .order_by("partSeq", false)
        .disable_authz()
        .list()?;
    Ok(parts
        .values()
        .iter()
        .filter_map(|part| text_of(part, "textValue"))
        .collect::<Vec<_>>()
        .join("\n\n"))
}

/// A worker's run ended: its manager goes on with the answer and the spend (`remote` input with `workerRunId`). A
/// manager that ended meanwhile takes nothing; a failure is logged.
pub(crate) fn child_ended(factory: &Arc<ExecutionContextFactory>, child_run_id: &str) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let given = quietly(|| -> Result<Option<(String, String, String, Json)>, Error> {
        let Some(row) = facade
            .find(RUN)?
            .eq("agentRunId", Value::string(child_run_id))
            .disable_authz()
            .one()?
        else {
            return Ok(None);
        };
        let Some(parent) = text_of(&row, "parentRunId") else {
            return Ok(None);
        };
        let child = super::RunRow::of(&row);
        let answer = answer_of(&facade, &child.conversation_id)?;
        let text = if answer.trim().is_empty() {
            text_of(&row, "errorText").unwrap_or_default()
        } else {
            answer
        };
        let data = json!({"workerRunId": child_run_id, "agentId": child.agent_id, "state": child.state.wire(),
            "tokens": child.input_tokens.saturating_add(child.output_tokens), "cost": child.cost.to_string()});
        Ok(Some((parent, child.user_id, text, data)))
    });
    match given {
        Ok(Some((parent, user_id, text, data))) => {
            let open = quietly(|| load_run(&facade, &parent))
                .ok()
                .flatten()
                .is_some_and(|run| !run.state.is_terminal());
            if !open {
                return;
            }
            if let Err(error) = quietly(|| charge(&facade, &parent, &data)) {
                tracing::error!(
                    "the spend of worker run {child_run_id} was not charged to its manager {parent}: {error}"
                );
            }
            if let Err(error) = super::submit_input(factory, &parent, &user_id, "remote", &text, Some(&data)) {
                tracing::error!("the end of worker run {child_run_id} did not reach its manager {parent}: {error}");
            }
        }
        Ok(None) => {}
        Err(error) => tracing::error!("the end of worker run {child_run_id} could not be read: {error}"),
    }
}

/// The worker's spend is the paused manager's: its tokens and cost added to the manager run's totals, which its next
/// step reads its budget from.
fn charge(facade: &EntityFacade, parent: &str, data: &Json) -> Result<(), Error> {
    let tokens = data.get("tokens").and_then(Json::as_u64).unwrap_or(0);
    let cost = data
        .get("cost")
        .and_then(Json::as_str)
        .and_then(|cost| cost.parse::<rust_decimal::Decimal>().ok())
        .unwrap_or_default();
    super::in_tx(facade, || {
        let Some(mut row) = facade
            .find(RUN)?
            .eq("agentRunId", Value::string(parent))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(());
        };
        let input = crate::int_of(&row, "inputTokens").unwrap_or(0);
        row.set(
            "inputTokens",
            Value::I64(input.saturating_add(i64::try_from(tokens).unwrap_or(i64::MAX))),
        );
        let before = crate::decimal_of(&row, "cost").unwrap_or_default();
        row.set("cost", Value::Decimal(before + cost));
        row.update(facade)
    })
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
        if let Err(error) = super::cancel_run(factory, &child.run_id, None) {
            tracing::error!(
                "worker run {} of the ended run {run_id} was not canceled: {error}",
                child.run_id
            );
        }
    }
}

/// After the transaction that ended run `run_id` (a manager's or a worker's, `parent` its manager): its workers are
/// canceled and, for a worker, its manager goes on.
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
    let work = move || {
        cancel_children(&factory, &run_id);
        if parent.is_some() {
            child_ended(&factory, &run_id);
        }
    };
    match facade.transactions_for(RUN) {
        Ok(tx) if tx.in_transaction() => {
            let held = Arc::new(std::sync::Mutex::new(Some(work)));
            let later = Arc::clone(&held);
            let registered = tx.on_commit(move || {
                if let Some(work) = moqui_lib::sync::lock(&later).take() {
                    // its own thread: the manager's resume claims a lease and queues a step
                    let _ = std::thread::Builder::new().name("agent-worker-end".into()).spawn(work);
                }
            });
            if registered.is_err() {
                tracing::warn!("the end of a run could not reach its workers or manager: the commit hook was refused");
            }
        }
        _ => work(),
    }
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
    let work = move || {
        let Some(facade) = factory.entity() else {
            return;
        };
        let Some(manager) = quietly(|| load_run(&facade, &parent)).ok().flatten() else {
            return;
        };
        let mut sink = super::EventSink::new(&factory, &facade, &parent, &manager.user_id);
        sink.emit(
            "worker.waiting",
            json!({"runId": parent, "workerRunId": run_id, "pauseKind": pause_kind}),
        );
        if let Err(error) = quietly(|| sink.flush()) {
            tracing::warn!("the manager {parent} of worker run {run_id} was not told it waits: {error}");
        }
    };
    match facade.transactions_for(RUN) {
        Ok(tx) if tx.in_transaction() => {
            let held = Arc::new(std::sync::Mutex::new(Some(work)));
            let later = Arc::clone(&held);
            if tx
                .on_commit(move || {
                    if let Some(work) = moqui_lib::sync::lock(&later).take() {
                        work();
                    }
                })
                .is_err()
            {
                tracing::warn!("a worker's pause could not reach its manager: the commit hook was refused");
            }
        }
        _ => work(),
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
