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

//! The workers of a conversation as its user sees them (docs/ai/Assist.md "Workers"): a card for each task its runs gave,
//! in `GET conversation` (`tasks`). A worker's own thread is its conversation, which its user opens as any of theirs; its
//! approvals and questions are among the conversation's cards. The result of a worker that keeps to local models is on its
//! card whole, and goes on to a manager elsewhere as its user says ([`task_answer`]).

use serde_json::{json, Value as Json};

use super::read::pause_code;
use super::{Answer, Caller, DrawerError, Params};
use crate::run::tasks::{self, Delivery, SentAs, Task, TaskState};
use crate::run::{self, quietly, AgentDef};

/// The tasks a conversation answers at most, the newest.
const CARDS: usize = 50;

/// The cards of the tasks that the runs of `conversation_id`, the caller's, gave: oldest first.
pub(super) fn cards(caller: &Caller, conversation_id: &str, admin: bool) -> Result<Vec<Json>, DrawerError> {
    let tasks = quietly(|| tasks::of_conversation(&caller.facade, conversation_id))?;
    let from = tasks.len().saturating_sub(CARDS);
    tasks[from..].iter().map(|task| card(caller, task, admin)).collect()
}

/// `POST taskAnswer`: what the user lets go on to the manager of a result that waits for them (`taskId`; `as` `send`, `edit`
/// with the `text` to send instead, or `done`, that it is done and no more; `shown`, the card's mark of what they read).
/// Decided as an approval is, only from the user's own session.
pub(super) fn task_answer(caller: &Caller, params: &Params) -> Answer {
    let task_id = params.required("taskId")?;
    let decider = super::write::drawer_decider(params)?;
    let sent = params.required("as")?;
    let sent = SentAs::parse(&sent)
        .ok_or_else(|| DrawerError::invalid(format!("{sent} is not a way to send it; it is send, edit or done")))?;
    let (text, shown) = (params.text("text"), params.required("shown")?);
    tasks::decide(&caller.factory, &task_id, &decider, sent, text.as_deref(), &shown)
        .map_err(|error| super::write::decide_error(error, "task", &task_id))?;
    Ok(json!({"taskId": task_id, "sentAs": sent.as_str()}))
}

/// A task's card: who has it, how it stands, what its worker does now, the model that answers it and what it spent.
fn card(caller: &Caller, task: &Task, admin: bool) -> Result<Json, DrawerError> {
    let facade = &caller.facade;
    let worker = quietly(|| AgentDef::load(facade, &task.agent_id))?;
    let child = quietly(|| run::load_run(facade, &task.child_run_id))?;
    let working = task.state == TaskState::Working;
    let model = quietly(|| run::model::last_model(facade, &task.child_run_id))?;
    let spent = quietly(|| run::spend::by_model(facade, &task.child_run_id))?;
    let spent: Vec<Json> = spent
        .iter()
        .map(|(model, spend)| {
            json!({"modelId": model, "inputTokens": spend.input, "outputTokens": spend.output,
                "cost": if admin { json!(spend.cost.to_string()) } else { Json::Null }})
        })
        .collect();
    Ok(json!({
        "taskId": task.task_id,
        "title": task.title,
        "agentId": task.agent_id,
        "agentName": worker.map(|worker| worker.name).filter(|name| !name.is_empty()).unwrap_or_else(|| task.agent_id.clone()),
        "managerRunId": task.run_id,
        "runId": task.child_run_id,
        "conversationId": task.child_conversation_id,
        "turn": task.turn,
        "state": task.state.as_str(),
        "cause": task.cause,
        // what it waits for while it works: its user's approval or answer
        "waitsFor": child.as_ref().filter(|run| working && run.state.is_paused()).and_then(|run| run.pause_kind).map(pause_code),
        "lastLine": if working { quietly(|| tasks::last_line(facade, &task.child_run_id))? } else { None },
        "modelId": model.as_ref().map(|(model, _)| model),
        "fellBackFrom": model.as_ref().and_then(|(_, from)| from.as_ref()),
        "spend": spent,
        // the result that waits for the user: whole, whatever they let go on of it
        "answer": if task.delivery == Some(Delivery::WithUser) {
            json!({"text": task.result, "images": super::pictures::shown(&task.images), "shown": task.shown()})
        } else {
            Json::Null
        },
        "delivery": task.delivery.map(Delivery::as_str),
        "sentAs": task.sent_as.map(SentAs::as_str),
        "createdDate": task.created,
        "endedDate": task.ended,
    }))
}
