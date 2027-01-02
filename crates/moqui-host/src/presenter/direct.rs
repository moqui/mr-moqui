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

//! Directing a presenter (plans/archive/Assist-Presenter.md §2.6, AP3): the call's hosts and the directors they name
//! send requests (a mention of the presenter in the call's room, or the panel's box); anyone else in the call asks, and
//! a host approves the ask once, approves it and makes the asker a director, or declines it; a host drops a waiting
//! request or cancels the running one. The narration line before a run's first browser act, and the content tab's
//! reload after a write the room approved.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use moqui_lib::sync::lock;
use moqui_llm::presenter::{RoomRequest, Routed};
use moqui_llm::run::observe::RunEvents;
use serde_json::{json, Value as Json};

use super::services::{in_context, one, text, Out};
use super::{REQUEST, SESSION};

const DIRECTOR: &str = "moqui.agent.AgentPresenterDirector";

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        register_services,
        ..moqui_core::extension::Extension::EMPTY
    }
}

fn register_services(map: &mut BTreeMap<&'static str, moqui_core::extension::RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, grant_presenter_director)?;
    moqui_core::rust_service!(map, revoke_presenter_director)?;
    moqui_core::rust_service!(map, ask_presenter)?;
    moqui_core::rust_service!(map, decide_presenter_ask)?;
    moqui_core::rust_service!(map, drop_presenter_request)?;
    moqui_core::rust_service!(map, cancel_presenter_request)?;
    Ok(())
}

type Parameters = BTreeMap<String, Value>;

fn param(parameters: &Parameters, key: &str) -> String {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn refuse(reason_code: &str, message: &str) -> Out {
    let message = message.to_string();
    ExecutionContext::with_current(|ec| ec.message().add_error(message));
    Ok(BTreeMap::from([("reasonCode".to_string(), Value::string(reason_code))]))
}

fn me() -> String {
    moqui_core::user::current_user_id().ok().flatten().unwrap_or_default()
}

fn now() -> Value {
    moqui_core::user::stamp_value(moqui_core::user::now_millis())
}

/// Whether `user_id` is a host of the session's call: an admitted `CprHost` participant of a call not ended.
pub(crate) fn is_host(facade: &EntityFacade, session: &EntityValue, user_id: &str) -> Result<bool, LibError> {
    if user_id.is_empty() {
        return Ok(false);
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let Some(call) = one(
        facade,
        "moqui.call.CallSession",
        "callSessionId",
        &text(session, "callSessionId"),
    )?
    else {
        return Ok(false);
    };
    if text(&call, "statusId") == "CssEnded" {
        return Ok(false);
    }
    let participant = facade
        .find("moqui.call.CallParticipant")?
        .eq("callSessionId", Value::string(text(session, "callSessionId")))
        .eq("userId", Value::string(user_id))
        .use_cache(false)
        .one()?;
    Ok(participant
        .is_some_and(|row| text(&row, "roleEnumId") == "CprHost" && text(&row, "admissionStatusId") == "CasAdmitted"))
}

/// Whether `user_id` is a director a host named, not revoked.
fn is_director(facade: &EntityFacade, session_id: &str, user_id: &str) -> Result<bool, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    Ok(facade
        .find(DIRECTOR)?
        .eq("presenterSessionId", Value::string(session_id))
        .eq("userId", Value::string(user_id))
        .condition(EntityFacade::grant_in_effect(now()))
        .use_cache(false)
        .count()?
        > 0)
}

/// Whether `user_id` directs the session: a host of its call, or a director still admitted to it (a participant a host
/// removed no longer directs).
pub(crate) fn may_direct(facade: &EntityFacade, session: &EntityValue, user_id: &str) -> Result<bool, LibError> {
    Ok(is_host(facade, session, user_id)?
        || (is_director(facade, &text(session, "presenterSessionId"), user_id)? && in_call(facade, session, user_id)?))
}

/// Why a request ended with its sender's leave to direct.
pub(crate) const NO_DIRECTOR: &str =
    "the person who asked no longer directs the presenter, or is no longer in the call";

/// The longest text of a request asked from a call, in characters.
const MAX_ASK_TEXT: usize = 4_000;
/// The asks of one person that wait for a host in a session at most.
const MAX_ASKS_WAITING: i64 = 5;

/// Whether `request` may start, or go on: its sender still directs the session, or a host approved it as an ask, which
/// needs no director, only a sender who is still in the call.
pub(crate) fn may_go_on(facade: &EntityFacade, session: &EntityValue, request: &EntityValue) -> Result<bool, LibError> {
    let sender = text(request, "requestedByUserId");
    Ok(may_direct(facade, session, &sender)? || (text(request, "isAsk") == "Y" && in_call(facade, session, &sender)?))
}

/// Whether `user_id` is a signed-in participant of the session's call (an ask's sender); guests and phones are not.
fn in_call(facade: &EntityFacade, session: &EntityValue, user_id: &str) -> Result<bool, LibError> {
    if user_id.is_empty() {
        return Ok(false);
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let participant = facade
        .find("moqui.call.CallParticipant")?
        .eq("callSessionId", Value::string(text(session, "callSessionId")))
        .eq("userId", Value::string(user_id))
        .use_cache(false)
        .one()?;
    Ok(participant.is_some_and(|row| {
        text(&row, "admissionStatusId") == "CasAdmitted" && text(&row, "identityKindEnumId") != "CikGuest"
    }))
}

/// The directors of a session not revoked, for the notice.
pub(crate) fn directors(facade: &EntityFacade, session_id: &str) -> Vec<String> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    facade
        .find(DIRECTOR)
        .and_then(|find| {
            find.eq("presenterSessionId", Value::string(session_id))
                .condition(EntityFacade::grant_in_effect(now()))
                .use_cache(false)
                .list()
        })
        .map(|rows| rows.values().iter().map(|row| text(row, "userId")).collect())
        .unwrap_or_default()
}

/// A request row of `user` with `status` (queued, or asked).
pub(crate) fn add_request(
    facade: &EntityFacade,
    session_id: &str,
    user: &str,
    request_text: &str,
    thread_root: Option<i64>,
    status: &str,
) -> Result<String, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut row = facade.make_value(REQUEST)?;
    row.set_sequenced_id_primary(facade)?;
    let request_id = text(&row, "presenterRequestId");
    row.set("presenterSessionId", Value::string(session_id));
    row.set("requestedByUserId", Value::string(user));
    row.set("requestText", Value::string(request_text));
    row.set("statusId", Value::string(status));
    row.set("isAsk", Value::string(if status == "AgpqAsked" { "Y" } else { "N" }));
    if let Some(root) = thread_root {
        row.set("threadRootEventSeq", Value::I64(root));
    }
    row.set("requestDate", now());
    row.create(facade)?;
    Ok(request_id)
}

fn session_of(facade: &EntityFacade, parameters: &Parameters) -> Result<Option<EntityValue>, LibError> {
    one(
        facade,
        SESSION,
        "presenterSessionId",
        &param(parameters, "presenterSessionId"),
    )
}

fn notify(facade: &EntityFacade, session_id: &str) {
    if let Ok(Some(session)) = one(facade, SESSION, "presenterSessionId", session_id) {
        super::call::notify(facade, &session);
    }
}

/// Serialize director changes on the presentation, even before it has its first director.
fn change_director(parameters: &Parameters, facade: &EntityFacade, granting: bool) -> Out {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let session_id = param(parameters, "presenterSessionId");
    let Some(session) = facade
        .find(SESSION)?
        .eq("presenterSessionId", Value::string(&session_id))
        .for_update(true)
        .use_cache(false)
        .one()?
    else {
        return refuse("notFound", "Presenter not found");
    };
    if !is_host(facade, &session, &me())? {
        return refuse("notAllowed", "Only a host changes directors");
    }
    let user = param(parameters, "userId");
    if granting && !in_call(facade, &session, &user)? {
        return refuse("notFound", "That person is not in the call");
    }
    facade.lock_grant_periods(DIRECTOR, &session_id, &user)?;
    let instant = now();
    let mut current = facade
        .find(DIRECTOR)?
        .eq("presenterSessionId", Value::string(&session_id))
        .eq("userId", Value::string(&user))
        .condition(EntityFacade::grant_in_effect(instant.clone()))
        .use_cache(false)
        .list()?
        .into_values();
    if current.len() > 1 {
        return refuse("ambiguousGrant", "More than one current director grant");
    }
    let key = "agentPresenterDirectorId";
    let id = if let Some(mut row) = current.pop() {
        let id = text(&row, key);
        if !granting {
            let expected = param(parameters, key);
            if !expected.is_empty() && expected != id {
                return refuse("staleGrant", "The director grant changed");
            }
            row.set("thruDate", instant);
            row.update(facade)?;
            super::services::end_requests_of(facade, &session, &user)?;
        }
        id
    } else if granting {
        let mut row = facade.make_value(DIRECTOR)?;
        row.set_sequenced_id_primary(facade)?;
        row.set("presenterSessionId", Value::string(&session_id));
        row.set("userId", Value::string(&user));
        row.set("fromDate", instant);
        row.set("grantedByUserId", Value::string(me()));
        row.create(facade)?;
        text(&row, key)
    } else {
        return Ok(BTreeMap::new());
    };
    notify(facade, &session_id);
    Ok(BTreeMap::from([(key.to_string(), Value::string(id))]))
}

/// `grant#PresenterDirector`: a host names a user who directs the presenter.
fn grant_presenter_director(parameters: &Parameters, facade: &EntityFacade) -> Out {
    change_director(parameters, facade, true)
}

/// `revoke#PresenterDirector`: the person's waiting and running requests end with it, but for an ask a host approved.
fn revoke_presenter_director(parameters: &Parameters, facade: &EntityFacade) -> Out {
    change_director(parameters, facade, false)
}

/// Whether `user` has as many asks waiting for a host as one person may. Their session is locked, so that asks at the same
/// time are counted one after the other.
fn has_most_asks(facade: &EntityFacade, session_id: &str, user: &str) -> Result<bool, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    facade
        .find(SESSION)?
        .eq("presenterSessionId", Value::string(session_id))
        .for_update(true)
        .use_cache(false)
        .one()?;
    let waiting = facade
        .find(REQUEST)?
        .eq("presenterSessionId", Value::string(session_id))
        .eq("requestedByUserId", Value::string(user))
        .eq("statusId", Value::string("AgpqAsked"))
        .count()?;
    Ok(waiting >= MAX_ASKS_WAITING)
}

/// `ask#Presenter`: a signed-in participant who does not direct asks; a host decides.
fn ask_presenter(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(session) = session_of(facade, parameters)? else {
        return refuse("notFound", "Presenter not found");
    };
    let user = me();
    let request_text = param(parameters, "requestText");
    if request_text.is_empty() {
        return refuse("badRequest", "Say what you would like the presenter to do");
    }
    if request_text.chars().count() > MAX_ASK_TEXT {
        return refuse("badRequest", "That is too long: say it in fewer words");
    }
    if text(&session, "statusId") == "AgpnEnded" || !in_call(facade, &session, &user)? {
        return refuse("notFound", "Presenter not found");
    }
    let session_id = text(&session, "presenterSessionId");
    let status = if may_direct(facade, &session, &user)? {
        "AgpqQueued"
    } else {
        "AgpqAsked"
    };
    if status == "AgpqAsked" && has_most_asks(facade, &session_id, &user)? {
        return refuse("tooMany", "Wait until a host has decided what you asked before");
    }
    let request_id = add_request(facade, &session_id, &user, &request_text, None, status)?;
    if status == "AgpqQueued" {
        if let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) {
            super::services::start_next(&factory, facade, &session_id);
        }
    }
    notify(facade, &session_id);
    Ok(BTreeMap::from([
        ("presenterRequestId".to_string(), Value::string(request_id)),
        ("statusId".to_string(), Value::string(status)),
    ]))
}

/// The request of the parameters and its session, when the caller is a host of its call.
fn hosts_request(
    facade: &EntityFacade,
    parameters: &Parameters,
) -> Result<Result<(EntityValue, EntityValue), Out>, LibError> {
    let Some(request) = one(
        facade,
        REQUEST,
        "presenterRequestId",
        &param(parameters, "presenterRequestId"),
    )?
    else {
        return Ok(Err(refuse("notFound", "Request not found")));
    };
    let Some(session) = one(
        facade,
        SESSION,
        "presenterSessionId",
        &text(&request, "presenterSessionId"),
    )?
    else {
        return Ok(Err(refuse("notFound", "Request not found")));
    };
    if !is_host(facade, &session, &me())? {
        return Ok(Err(refuse(
            "notAllowed",
            "Only a host decides the presenter's requests",
        )));
    }
    Ok(Ok((request, session)))
}

fn set_request_status(facade: &EntityFacade, request: &EntityValue, status: &str) -> Result<(), LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut row = request.clone();
    row.set("statusId", Value::string(status));
    row.set("decidedByUserId", Value::string(me()));
    if matches!(status, "AgpqDeclined" | "AgpqDropped") {
        row.set("endDate", now());
    }
    row.update(facade)
}

/// `decide#PresenterAsk`: `once` queues it, `director` queues it and makes the asker a director, `decline` declines.
fn decide_presenter_ask(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let (request, session) = match hosts_request(facade, parameters)? {
        Ok(found) => found,
        Err(refusal) => return refusal,
    };
    if text(&request, "statusId") != "AgpqAsked" {
        return refuse("decided", "This ask was decided already");
    }
    let session_id = text(&session, "presenterSessionId");
    match param(parameters, "decision").as_str() {
        "decline" => set_request_status(facade, &request, "AgpqDeclined")?,
        decision @ ("once" | "director") => {
            set_request_status(facade, &request, "AgpqQueued")?;
            if decision == "director" {
                let mut grant = BTreeMap::new();
                grant.insert("presenterSessionId".to_string(), Value::string(&session_id));
                grant.insert("userId".to_string(), Value::string(text(&request, "requestedByUserId")));
                grant_presenter_director(&grant, facade)?;
            }
            if let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) {
                super::services::start_next(&factory, facade, &session_id);
            }
        }
        _ => return refuse("badRequest", "decision is once, director or decline"),
    }
    notify(facade, &session_id);
    Ok(BTreeMap::new())
}

/// `drop#PresenterRequest`: a host drops a waiting request.
fn drop_presenter_request(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let (request, session) = match hosts_request(facade, parameters)? {
        Ok(found) => found,
        Err(refusal) => return refusal,
    };
    if !matches!(text(&request, "statusId").as_str(), "AgpqQueued" | "AgpqAsked") {
        return refuse("notWaiting", "Only a waiting request is dropped");
    }
    set_request_status(facade, &request, "AgpqDropped")?;
    notify(facade, &text(&session, "presenterSessionId"));
    Ok(BTreeMap::new())
}

/// `cancel#PresenterRequest`: a host cancels the running request; the next starts.
fn cancel_presenter_request(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let (request, session) = match hosts_request(facade, parameters)? {
        Ok(found) => found,
        Err(refusal) => return refusal,
    };
    if text(&request, "statusId") != "AgpqRunning" {
        return refuse("notRunning", "Only the running request is cancelled");
    }
    let session_id = text(&session, "presenterSessionId");
    // the host who cancelled it is named, so an MCP client's hold a host cancelled is not taken again at once
    // (super::control::take_hold); a pause's cancel names no one
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let mut named = request.clone();
        named.set("decidedByUserId", Value::string(me()));
        named.update(facade)?;
    }
    super::services::cancel_running(facade, &session_id)?;
    if let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) {
        super::services::start_next(&factory, facade, &session_id);
    }
    notify(facade, &session_id);
    Ok(BTreeMap::new())
}

/// A room message mentioning a presenter's chat user (the chat agent's `handle#ChatMessage`).
pub(crate) fn room_request(factory: &Arc<ExecutionContextFactory>, request: &RoomRequest) -> Routed {
    let routed = in_context(factory, |facade| {
        let calls = facade
            .find("moqui.call.CallSession")?
            .eq("chatRoomId", Value::string(&request.room_id))
            .condition(moqui_core::entity::Condition::not_equals(
                "statusId",
                Value::string("CssEnded"),
            ))
            .use_cache(false)
            .list()?;
        for call in calls.values() {
            let sessions = facade
                .find(SESSION)?
                .eq("callSessionId", Value::string(text(call, "callSessionId")))
                .condition(moqui_core::entity::Condition::not_equals(
                    "statusId",
                    Value::string("AgpnEnded"),
                ))
                .use_cache(false)
                .list()?;
            for session in sessions.values() {
                let profile = one(
                    facade,
                    "moqui.agent.AgentDefinition",
                    "agentId",
                    &text(session, "agentId"),
                )?;
                if profile.as_ref().map(|p| text(p, "chatUserId")).as_deref() != Some(request.agent_user_id.as_str()) {
                    continue;
                }
                let session_id = text(session, "presenterSessionId");
                if !may_direct(facade, session, &request.sender)? {
                    return Ok(Routed::Reply(
                        "Only the call's hosts and the people they name direct me; use Ask the presenter in the call."
                            .to_string(),
                    ));
                }
                add_request(
                    facade,
                    &session_id,
                    &request.sender,
                    &request.text,
                    request.thread_root,
                    "AgpqQueued",
                )?;
                super::services::start_next(factory, facade, &session_id);
                if let Some(session) = one(facade, SESSION, "presenterSessionId", &session_id)? {
                    if text(&session, "statusId") == "AgpnPaused" {
                        super::call::notify(facade, &session);
                        return Ok(Routed::Reply(
                            "I am paused; your request waits until a host resumes me.".to_string(),
                        ));
                    }
                    super::call::notify(facade, &session);
                }
                return Ok(Routed::Queued);
            }
        }
        Ok(Routed::NotPresenter)
    });
    routed.unwrap_or_else(|err| {
        tracing::error!("Assist presenter: a room message was not routed: {err}");
        Routed::NotPresenter
    })
}

/// The text of a run before its first browser act, kept until it is posted.
fn pending_text() -> &'static Mutex<HashMap<String, String>> {
    static TEXT: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    TEXT.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The tool calls of each run whose approval was given and whose result has not come yet.
fn approved_calls() -> &'static Mutex<HashMap<String, HashSet<String>>> {
    static CALLS: OnceLock<Mutex<HashMap<String, HashSet<String>>>> = OnceLock::new();
    CALLS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The narration line (§2.6): the run's first text, posted in the room as the presenter's before its first browser act;
/// and the content tab reloaded once a write the room approved is done (§2.8), never at the decision or on a decline.
pub(crate) fn narrate(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, batch: &RunEvents) {
    for (_, kind, payload) in &batch.events {
        match kind.as_str() {
            "text.chunk" => {
                let chunk = payload.get("text").and_then(Json::as_str).unwrap_or_default();
                let mut pending = lock(pending_text());
                let text = pending.entry(batch.run_id.clone()).or_default();
                if text.chars().count() < 400 {
                    text.push_str(chunk);
                }
            }
            "tool.call" => {
                let tool = payload
                    .get("name")
                    .or_else(|| payload.get("tool"))
                    .and_then(Json::as_str)
                    .unwrap_or("");
                if tool == "browser" {
                    let said = lock(pending_text()).remove(&batch.run_id);
                    if let Some(said) = said {
                        post_narration(facade, &batch.run_id, &said);
                    }
                } else if tool == "screen" {
                    lock(pending_text()).remove(&batch.run_id);
                }
            }
            "approval.decided" => {
                let approved = payload.get("decision").and_then(Json::as_str) == Some("approve");
                if let (true, Some(call)) = (approved, payload.get("toolCallId").and_then(Json::as_str)) {
                    lock(approved_calls())
                        .entry(batch.run_id.clone())
                        .or_default()
                        .insert(call.to_string());
                }
            }
            "tool.result" => {
                let call = payload.get("toolCallId").and_then(Json::as_str).unwrap_or_default();
                let written = lock(approved_calls())
                    .get_mut(&batch.run_id)
                    .is_some_and(|calls| calls.remove(call));
                if written && payload.get("status").and_then(Json::as_str) == Some("done") {
                    reload_after_write(factory, facade, &batch.run_id);
                }
            }
            "run.done" => {
                lock(pending_text()).remove(&batch.run_id);
                lock(approved_calls()).remove(&batch.run_id);
            }
            _ => {}
        }
    }
}

fn post_narration(facade: &EntityFacade, run_id: &str, said: &str) {
    let line = said.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
    if line.is_empty() {
        return;
    }
    let found = (|| -> Result<Option<(EntityValue, String, String)>, LibError> {
        let Some(request) = one(facade, REQUEST, "agentRunId", run_id)? else {
            return Ok(None);
        };
        if text(&request, "narrated") == "Y" {
            return Ok(None);
        }
        let Some(session) = one(
            facade,
            SESSION,
            "presenterSessionId",
            &text(&request, "presenterSessionId"),
        )?
        else {
            return Ok(None);
        };
        let room = one(
            facade,
            "moqui.call.CallSession",
            "callSessionId",
            &text(&session, "callSessionId"),
        )?
        .map(|call| text(&call, "chatRoomId"))
        .unwrap_or_default();
        let chat_user = one(
            facade,
            "moqui.agent.AgentDefinition",
            "agentId",
            &text(&session, "agentId"),
        )?
        .map(|profile| text(&profile, "chatUserId"))
        .unwrap_or_default();
        Ok(Some((request, room, chat_user)))
    })();
    let Ok(Some((request, room, chat_user))) = found else {
        return;
    };
    if room.is_empty() || chat_user.is_empty() {
        return;
    }
    let thread = text(&request, "threadRootEventSeq").parse::<i64>().ok();
    moqui_llm::presenter::post_line(&room, &chat_user, thread, &moqui_llm::tools::format::cut(line, 200));
    let mut row = request.clone();
    row.set("narrated", Value::string("Y"));
    if let Err(err) = row.update(facade) {
        tracing::debug!("Assist presenter: the narration of run {run_id} was not noted: {err}");
    }
}

/// The content tab opens its page again, so viewers see the write the room approved.
fn reload_after_write(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, run_id: &str) {
    let Ok(Some(request)) = one(facade, REQUEST, "agentRunId", run_id) else {
        return;
    };
    let Ok(Some(session)) = one(
        facade,
        SESSION,
        "presenterSessionId",
        &text(&request, "presenterSessionId"),
    ) else {
        return;
    };
    let url = text(&session, "currentUrl");
    let Some(presenter) = super::presenter() else {
        return;
    };
    if url.is_empty() || text(&session, "ownerInstanceId") != super::own_node(factory) {
        return;
    }
    let message = json!({ "type": "command", "session": text(&session, "presenterSessionId"),
        "command": { "action": "open", "url": url } });
    let worker = text(&session, "workerId");
    std::thread::spawn(move || {
        if let Err(err) = presenter.request(&worker, message, std::time::Duration::from_secs(30)) {
            tracing::debug!("Assist presenter: the content tab was not reloaded: {err}");
        }
    });
}

/// The act log for the notice (§2.11): the last tool calls of the session's requests' runs, newest last.
pub(crate) fn acts(facade: &EntityFacade, session_id: &str) -> Vec<Json> {
    let found = (|| -> Result<Vec<Json>, LibError> {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let requests = facade
            .find(REQUEST)?
            .eq("presenterSessionId", Value::string(session_id))
            .condition(moqui_core::entity::Condition::not_equals("agentRunId", Value::Null))
            .order_by("requestDate", true)
            .limit(5)
            .use_cache(false)
            .list()?;
        let mut out = Vec::new();
        for request in requests.values() {
            let calls = facade
                .find("moqui.agent.AgentToolCall")?
                .eq("agentRunId", Value::string(text(request, "agentRunId")))
                .order_by("createdDate", true)
                .limit(20)
                .use_cache(false)
                .list()?;
            for call in calls.values() {
                let args: Json = serde_json::from_str(&text(call, "argumentsJson")).unwrap_or(Json::Null);
                out.push(json!({
                    "tool": text(call, "toolName"),
                    "action": args.get("action").and_then(Json::as_str).unwrap_or(""),
                    "summary": moqui_llm::tools::format::cut(&text(call, "resultSummary"), 160),
                    "url": args.get("url").and_then(Json::as_str).unwrap_or(""),
                    "at": text(call, "createdDate"),
                    "by": text(request, "requestedByUserId"),
                }));
            }
        }
        out.truncate(20);
        out.reverse();
        Ok(out)
    })();
    found.unwrap_or_default()
}
