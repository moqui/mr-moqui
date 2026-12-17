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

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::read::pause_code;
use super::{Answer, Caller, DrawerError, Params};
use crate::registry::Registry;
use crate::run::tasks::{self, Delivery, SentAs, Task, TaskState};
use crate::run::wall::{self, Place};
use crate::run::{self, answers, quietly, AgentDef, RunRow};
use crate::{millis_of, text_of};

/// The tasks a conversation answers at most, the newest.
const CARDS: usize = 50;

/// The cards of the tasks that the runs of `conversation_id`, the caller's, gave: oldest first.
pub(super) fn cards(caller: &Caller, conversation_id: &str, admin: bool) -> Result<Vec<Json>, DrawerError> {
    let tasks = quietly(|| tasks::of_conversation(&caller.facade, conversation_id))?;
    let from = tasks.len().saturating_sub(CARDS);
    tasks[from..].iter().map(|task| card(caller, task, admin)).collect()
}

/// The cards of the tasks at work of the runs of `conversation_id`, for a client that asks for the events of one again and
/// again and so is told nothing live; none when none is open.
pub(super) fn open_cards(caller: &Caller, conversation_id: &str, admin: bool) -> Result<Vec<Json>, DrawerError> {
    let tasks = quietly(|| tasks::of_conversation(&caller.facade, conversation_id))?;
    let open = tasks.iter().filter(|task| task.is_open());
    open.map(|task| card(caller, task, admin)).collect()
}

/// What a worker's conversation says of where its user came from: the conversation of its manager with its title, and the
/// task. Null for any other conversation.
pub(super) fn opened_from(caller: &Caller, conversation: &EntityValue) -> Result<Json, DrawerError> {
    let Some(manager_run) = text_of(conversation, "parentRunId") else {
        return Ok(Json::Null);
    };
    let child_id = text_of(conversation, "conversationId").unwrap_or_default();
    Ok(quietly(|| -> Result<Json, Error> {
        let Some(manager) = run::load_run(&caller.facade, &manager_run)? else {
            return Ok(Json::Null);
        };
        let row = row_of(
            &caller.facade,
            run::CONVERSATION,
            "conversationId",
            &manager.conversation_id,
        )?;
        let task = tasks::of_conversation(&caller.facade, &manager.conversation_id)?
            .into_iter()
            .find(|task| task.child_conversation_id == child_id);
        Ok(
            json!({"conversationId": manager.conversation_id, "title": row.as_ref().and_then(|row| text_of(row, "title")),
            "taskId": task.as_ref().map(|task| &task.task_id), "taskTitle": task.as_ref().map(|task| &task.title)}),
        )
    })?)
}

/// The answers that wait for the user's decision, for what waits for them everywhere: no word of a worker's.
pub(super) fn waiting(caller: &Caller) -> Result<Vec<Json>, DrawerError> {
    let tasks = quietly(|| tasks::with_user(&caller.facade, &caller.user_id))?;
    let over = answers::Times::of(&caller.factory).over;
    tasks
        .iter()
        .map(|task| {
            let conversation = quietly(|| {
                row_of(
                    &caller.facade,
                    run::CONVERSATION,
                    "conversationId",
                    &task.conversation_id,
                )
            })?;
            let of = |field: &str| conversation.as_ref().and_then(|row| text_of(row, field));
            Ok(
                json!({"kind": "workerAnswer", "taskId": task.task_id, "runId": task.run_id,
                "conversationId": task.conversation_id, "conversationTitle": of("title"),
                "surface": conversation.as_ref().map(super::read::surface_code), "summary": task.title,
                "createdDate": task.asked, "expiresAt": task.asked.zip(over).map(|(asked, over)| asked + over)}),
            )
        })
        .collect()
}

fn row_of(facade: &EntityFacade, entity: &str, field: &str, id: &str) -> Result<Option<EntityValue>, Error> {
    facade.find(entity)?.eq(field, Value::string(id)).disable_authz().one()
}

/// A model as its user knows it: its own name and where its calls go, from the endpoint itself (its description and the host
/// of its address, none for an engine of this server), and whether that keeps what it is sent on the site.
fn spoken(facade: &EntityFacade, registry: &Registry, model_id: &str) -> Result<Json, Error> {
    let described = |entity: &str, field: &str, id: &str| -> Result<Option<String>, Error> {
        Ok(row_of(facade, entity, field, id)?.and_then(|row| text_of(&row, "description")))
    };
    let model = registry.models.get(model_id).map(|model| &model.conf);
    let name = match described("moqui.llm.LlmModel", "modelId", model_id)? {
        Some(name) => name,
        None => model
            .map(|model| model.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| model_id.to_string()),
    };
    let endpoint = model
        .and_then(|model| registry.endpoints.get(&model.endpoint))
        .map(|endpoint| &endpoint.conf);
    let at = match endpoint {
        None => None,
        Some(endpoint) => {
            let known = described("moqui.llm.LlmEndpoint", "llmEndpointId", &endpoint.id)?;
            let host = host_of(&endpoint.url);
            match (known, host) {
                (Some(known), Some(host)) => Some(format!("{known} ({host})")),
                (known, host) => known.or(host),
            }
        }
    };
    Ok(json!({"modelId": model_id, "name": name, "at": at, "local": endpoint.is_some_and(|endpoint| endpoint.local)}))
}

/// The host of a URL, with no user, port or path.
fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = if host.starts_with('[') {
        host.split_inclusive(']').next()?
    } else {
        host.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_string())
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

/// The name of the agent that gave `task`, as its user knows it: their own for their assistant.
fn manager_name(caller: &Caller, task: &Task) -> Result<String, Error> {
    let Some(manager) = run::load_run(&caller.facade, &task.run_id)? else {
        return Ok(crate::name::DEFAULT_NAME.to_string());
    };
    if crate::name::personal(&manager.agent_id, manager.surface) {
        return Ok(crate::name::assistant_name(
            &manager.agent_id,
            &caller.user_id,
            manager.surface,
        ));
    }
    let name = AgentDef::load(&caller.facade, &manager.agent_id)?.map(|agent| agent.name);
    Ok(name.filter(|name| !name.is_empty()).unwrap_or(manager.agent_id))
}

/// A task's card: who has it, how it stands, what its worker does now, the model that answers it and what it spent.
fn card(caller: &Caller, task: &Task, admin: bool) -> Result<Json, DrawerError> {
    let facade = &caller.facade;
    let worker = quietly(|| AgentDef::load(facade, &task.agent_id))?;
    let child_row = quietly(|| row_of(facade, run::RUN, "agentRunId", &task.child_run_id))?;
    let child = child_row.as_ref().map(RunRow::of);
    let registry = crate::facade(&caller.factory).registry(facade);
    let began = child_row
        .as_ref()
        .and_then(|row| row.get("submittedDate").and_then(millis_of))
        .or(task.created);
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
    // the result that waits for the user: whole, with where it would go and until when they may say
    let answer = if task.delivery == Some(Delivery::WithUser) {
        let to = quietly(|| -> Result<(Json, Place), Error> {
            let manager =
                run::load_run(facade, &task.run_id)?.ok_or_else(|| Error::new("the run that asked for it is gone"))?;
            let to = wall::calls_now(&caller.factory, facade, &manager)?;
            Ok((spoken(facade, &registry, &to.model.id)?, Place::of(&to)))
        });
        // it cannot be sent then, only told as done
        let (to, place) = to.map_or_else(
            |error: Error| {
                tracing::error!(
                    "where the answer of task {} would go could not be read: {error}",
                    task.task_id
                );
                (Json::Null, None)
            },
            |(to, place)| (to, Some(place)),
        );
        let times = answers::Times::of(&caller.factory);
        // they sent it, and it would have gone to another model than that by then
        let again = task.sent_to.is_some();
        json!({"text": task.result, "hidden": task.hidden, "images": super::pictures::shown(&task.images),
            "shown": task.shown(place.as_ref()), "to": to, "again": again,
            "yours": task.sent_text.as_ref().filter(|_| again),
            "until": task.asked.zip(times.over).map(|(asked, over)| asked + over)})
    } else {
        Json::Null
    };
    let ended = task.ended.unwrap_or_else(run::now_millis);
    Ok(json!({
        "taskId": task.task_id,
        "title": task.title,
        "agentId": task.agent_id,
        "agentName": worker.map(|worker| worker.name).filter(|name| !name.is_empty()).unwrap_or_else(|| task.agent_id.clone()),
        // as the user knows it
        "managerName": quietly(|| manager_name(caller, task))?,
        "managerRunId": task.run_id,
        "toolCallId": task.tool_call_id,
        "runId": task.child_run_id,
        "conversationId": task.child_conversation_id,
        "turn": task.turn,
        "state": task.state.as_str(),
        "cause": task.cause,
        // what it waits for while it works: its user's approval or answer
        "waitsFor": child.as_ref().filter(|run| working && run.state.is_paused()).and_then(|run| run.pause_kind).map(pause_code),
        "lastLine": if working { quietly(|| tasks::last_line(facade, &task.child_run_id))? } else { None },
        "model": model.as_ref().map(|(model, _)| quietly(|| spoken(facade, &registry, model))).transpose()?,
        "fellBackFrom": model.as_ref().and_then(|(_, from)| from.as_ref()),
        "spend": spent,
        "seconds": began.map(|began| (ended - began).max(0) / 1000),
        "answer": answer,
        "delivery": task.delivery.map(Delivery::as_str),
        "sentAs": task.sent_as.map(SentAs::as_str),
        // its user did not decide, and the time for it ran out
        "timedOut": task.timed_out,
        "createdDate": task.created,
        "endedDate": task.ended,
    }))
}

#[cfg(test)]
mod tests {
    use super::host_of;

    #[test]
    fn an_endpoint_is_named_by_its_host_alone() {
        for (url, host) in [
            ("https://api.example.com/v1", Some("api.example.com")),
            ("http://user:pass@10.0.0.7:8080?x=1", Some("10.0.0.7")),
            ("http://[::1]:11434/v1", Some("[::1]")),
            ("", None),
            ("https://", None),
        ] {
            assert_eq!(host_of(url).as_deref(), host, "{url}");
        }
    }
}
