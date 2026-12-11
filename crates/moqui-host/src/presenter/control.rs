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

//! An MCP client directing a presenter itself (the `present` tool, [`moqui_llm::presenter::Control`]). Its hold on a
//! session is a request of its user, running while the client directs it, so the call's queue waits and the hosts see
//! it in the panel (and cancel it there); the request's `agentRunId` is [`KEY_PREFIX`] and its id, by which the
//! `browser` tool's provider finds the session and checks it as it checks a presenter run's. `start` is
//! `start#PresenterSession` as the caller; a caller who directs a live session whose queue is empty (one a host started
//! in the call, or one whose request a pause cancelled) holds it with a new request. Every call checks that the caller
//! still directs the session ([`super::direct::may_direct`]) and keeps the session from its idle stop.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::service::call::{sync_with_owned, CallOptions};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value};
use moqui_llm::presenter::{Control, ControlStart};

use super::services::{one, text};
use super::{REQUEST, SESSION};

/// How a request an MCP client holds a session by is keyed (its `agentRunId`): never a run's id.
pub(crate) const KEY_PREFIX: &str = "mcp:";

/// How long a start waits for the session to go live (its call tab joining the call).
const LIVE_WAIT: Duration = Duration::from_secs(15);

/// What the panel shows of an MCP client's request.
const REQUEST_TEXT: &str = "Directed by an MCP client";

/// Whether this node can start and work a presenter: it is on, and a browser worker is connected.
pub(crate) fn available() -> bool {
    super::enabled() && super::presenter().is_some_and(|presenter| presenter.links.any())
}

fn now() -> Value {
    moqui_core::user::stamp_value(moqui_core::user::now_millis())
}

fn me() -> String {
    moqui_core::user::current_user_id().ok().flatten().unwrap_or_default()
}

fn failed(err: &LibError) -> String {
    tracing::error!("Assist presenter: an MCP client's call failed: {err}");
    "the presenter could not be read".to_string()
}

/// `start`: `start#PresenterSession` as the caller (its own checks: a host of the call, the profile's use, the call's
/// encryption and room, a worker), then the caller's request it holds the session by.
pub(crate) fn start(factory: &Arc<ExecutionContextFactory>, request: &ControlStart) -> Result<Control, String> {
    let facade = factory.entity().ok_or("the presenter could not be read")?;
    let user = me();
    if user.is_empty() || user != request.user_id {
        return Err("the presenter starts only as the signed-in caller".to_string());
    }
    let profile = if request.profile_id.is_empty() {
        only_profile(&facade, &user)?
    } else {
        request.profile_id.clone()
    };
    let mut parameters = BTreeMap::from([
        ("callSessionId".to_string(), Value::string(&request.call_session_id)),
        ("agentId".to_string(), Value::string(&profile)),
    ]);
    if !request.size.is_empty() {
        parameters.insert("size".to_string(), Value::string(&request.size));
    }
    // the service's own checks decide, as for the call's Present; its artifact is the call screen's, not the caller's
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    let out = sync_with_owned(
        "org.moqui.agent.PresenterServices.start#PresenterSession",
        parameters,
        &CallOptions {
            disable_authz: true,
            ..CallOptions::default()
        },
    )
    .map_err(|err| err.to_string())?;
    let errors = ExecutionContext::with_current(|ec| mark.map(|mark| ec.message().take_errors_since(mark)))
        .flatten()
        .unwrap_or_default();
    let session_id = out.get("presenterSessionId").map(to_plain_string).unwrap_or_default();
    if session_id.is_empty() || !errors.is_empty() {
        let reason = out.get("reasonCode").map(to_plain_string).unwrap_or_default();
        return Err(if errors.is_empty() {
            format!("The presenter did not start ({reason})")
        } else {
            errors.join("; ")
        });
    }
    let request = hold(&facade, &session_id, &user).map_err(|err| failed(&err))?;
    let deadline = Instant::now() + LIVE_WAIT;
    loop {
        let session = one(&facade, SESSION, "presenterSessionId", &session_id).map_err(|err| failed(&err))?;
        let status = session.as_ref().map(|row| text(row, "statusId")).unwrap_or_default();
        if status != "AgpnStarting" || Instant::now() >= deadline {
            let Some(session) = session else {
                return Err("The presenter ended as it started".to_string());
            };
            return control_of(&facade, &request, &session).map_err(|err| failed(&err));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The caller's only presenter profile, when no profile is named.
fn only_profile(facade: &EntityFacade, user: &str) -> Result<String, String> {
    let rows = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade
            .find("moqui.agent.AgentDefinition")
            .and_then(|find| find.use_cache(false).list())
            .map_err(|err| failed(&err))?
    };
    let profiles: Vec<&EntityValue> = rows
        .values()
        .iter()
        .filter(|row| super::services::presenter_profile(row) && super::services::may_use(row, user))
        .collect();
    match profiles.as_slice() {
        [profile] => Ok(text(profile, "agentId")),
        [] => Err("You may use no presenter profile on this server".to_string()),
        several => {
            let names: Vec<String> = several
                .iter()
                .map(|row| format!("{} ({})", text(row, "agentId"), text(row, "agentName")))
                .collect();
            Err(format!("Name the profileId to present with: {}", names.join(", ")))
        }
    }
}

/// A new request of `user` that holds the session, running.
fn hold(facade: &EntityFacade, session_id: &str, user: &str) -> Result<EntityValue, LibError> {
    let request_id = super::direct::add_request(facade, session_id, user, REQUEST_TEXT, None, "AgpqRunning")?;
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut row = one(facade, REQUEST, "presenterRequestId", &request_id)?
        .ok_or_else(|| LibError::new("the request was not kept"))?;
    row.set("agentRunId", Value::string(format!("{KEY_PREFIX}{request_id}")));
    row.set("startDate", now());
    row.update(facade)?;
    Ok(row)
}

fn control_of(facade: &EntityFacade, request: &EntityValue, session: &EntityValue) -> Result<Control, LibError> {
    let room = one(
        facade,
        "moqui.call.CallSession",
        "callSessionId",
        &text(session, "callSessionId"),
    )?
    .map(|call| text(&call, "chatRoomId"))
    .unwrap_or_default();
    Ok(Control {
        key: text(request, "agentRunId"),
        presenter_session_id: text(session, "presenterSessionId"),
        call_session_id: text(session, "callSessionId"),
        room_id: room,
        status: text(session, "statusId"),
        url: text(session, "currentUrl"),
        title: text(session, "currentTitle"),
    })
}

/// The presenter `user` directs over MCP: their running request's session (the one `named`, else their only one), or
/// a session they direct whose queue is empty, which a new request holds. They must still direct it.
pub(crate) fn control(
    factory: &Arc<ExecutionContextFactory>,
    user: &str,
    named: Option<&str>,
) -> Result<Control, String> {
    let facade = factory.entity().ok_or("the presenter could not be read")?;
    if user.is_empty() || user != me() {
        return Err("the presenter is directed only as the signed-in caller".to_string());
    }
    let found = (|| -> Result<Result<(EntityValue, EntityValue), String>, LibError> {
        let held = held_requests(&facade, user, named)?;
        let (request, session) = match held.as_slice() {
            [one_held] => {
                let session = one(
                    &facade,
                    SESSION,
                    "presenterSessionId",
                    &text(one_held, "presenterSessionId"),
                )?;
                match session {
                    Some(session) => (one_held.clone(), session),
                    None => return Ok(Err("Presenter not found".to_string())),
                }
            }
            [] => match free_session(&facade, user, named)? {
                Ok(session) => (hold(&facade, &text(&session, "presenterSessionId"), user)?, session),
                Err(why) => return Ok(Err(why)),
            },
            several => {
                let ids: Vec<String> = several.iter().map(|row| text(row, "presenterSessionId")).collect();
                return Ok(Err(format!(
                    "You direct more than one presenter: pass session, one of {}",
                    ids.join(", ")
                )));
            }
        };
        if !super::direct::may_direct(&facade, &session, user)? {
            return Ok(Err("Presenter not found".to_string()));
        }
        // a client at work keeps the session from its idle stop, as a request does
        let mut kept = session.clone();
        kept.set("lastRequestDate", now());
        {
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            kept.update(&facade)?;
        }
        Ok(Ok((request, session)))
    })()
    .map_err(|err| failed(&err))?;
    let (request, session) = found?;
    control_of(&facade, &request, &session).map_err(|err| failed(&err))
}

/// The running requests by which `user` holds sessions over MCP (of `named` only, when given).
fn held_requests(facade: &EntityFacade, user: &str, named: Option<&str>) -> Result<Vec<EntityValue>, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut find = facade
        .find(REQUEST)?
        .eq("requestedByUserId", Value::string(user))
        .eq("statusId", Value::string("AgpqRunning"))
        .condition(moqui_core::entity::Condition::like(
            "agentRunId",
            Value::string(format!("{KEY_PREFIX}%")),
        ));
    if let Some(named) = named {
        find = find.eq("presenterSessionId", Value::string(named));
    }
    Ok(find.use_cache(false).list()?.values().to_vec())
}

/// The session `user` may hold with a new request: the one `named`, else their only one, not ended, that they direct,
/// with no request running or waiting in its queue.
fn free_session(
    facade: &EntityFacade,
    user: &str,
    named: Option<&str>,
) -> Result<Result<EntityValue, String>, LibError> {
    let sessions: Vec<EntityValue> = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let mut find = facade
            .find(SESSION)?
            .condition(moqui_core::entity::Condition::not_equals(
                "statusId",
                Value::string("AgpnEnded"),
            ));
        if let Some(named) = named {
            find = find.eq("presenterSessionId", Value::string(named));
        }
        find.use_cache(false).list()?.values().to_vec()
    };
    let mut directed = Vec::new();
    for session in sessions {
        if super::direct::may_direct(facade, &session, user)? {
            directed.push(session);
        }
    }
    let session = match directed.as_slice() {
        [session] => session.clone(),
        [] if named.is_some() => return Ok(Err("Presenter not found".to_string())),
        [] => {
            return Ok(Err(
                "You direct no presenter: start one in a call you host with action start".to_string(),
            ))
        }
        several => {
            let ids: Vec<String> = several.iter().map(|row| text(row, "presenterSessionId")).collect();
            return Ok(Err(format!(
                "You direct more than one presenter: pass session, one of {}",
                ids.join(", ")
            )));
        }
    };
    let busy = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade
            .find(REQUEST)?
            .eq(
                "presenterSessionId",
                Value::string(text(&session, "presenterSessionId")),
            )
            .condition(moqui_core::entity::Condition::is_in(
                "statusId",
                vec![Value::string("AgpqQueued"), Value::string("AgpqRunning")],
            ))
            .use_cache(false)
            .count()?
    };
    if busy > 0 {
        return Ok(Err(
            "The presenter is working on the call's requests; ask again when its queue is empty".to_string(),
        ));
    }
    Ok(Ok(session))
}

/// `stop`: `end#PresenterSession` as the caller (a host of the call, or an AgentAdmin); a director who may not end it
/// lets it go, and the presentation goes on.
pub(crate) fn stop(factory: &Arc<ExecutionContextFactory>, user: &str, control: &Control) -> Result<(), String> {
    let facade = factory.entity().ok_or("the presenter could not be read")?;
    if user.is_empty() || user != me() {
        return Err("the presenter is stopped only as the signed-in caller".to_string());
    }
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    let out = sync_with_owned(
        "org.moqui.agent.PresenterServices.end#PresenterSession",
        BTreeMap::from([(
            "presenterSessionId".to_string(),
            Value::string(&control.presenter_session_id),
        )]),
        &CallOptions {
            disable_authz: true,
            ..CallOptions::default()
        },
    )
    .map_err(|err| err.to_string())?;
    let errors = ExecutionContext::with_current(|ec| mark.map(|mark| ec.message().take_errors_since(mark)))
        .flatten()
        .unwrap_or_default();
    if errors.is_empty()
        && out
            .get("reasonCode")
            .is_none_or(|reason| to_plain_string(reason).is_empty())
    {
        return Ok(());
    }
    // not a host: the caller's hold ends, the session goes on
    let released = (|| -> Result<(), LibError> {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let Some(mut request) = one(&facade, REQUEST, "agentRunId", &control.key)? else {
            return Ok(());
        };
        request.set("statusId", Value::string("AgpqDone"));
        request.set("endDate", now());
        request.update(&facade)?;
        super::services::start_next(factory, &facade, &control.presenter_session_id);
        Ok(())
    })();
    released.map_err(|err| failed(&err))?;
    Err("Only a host of the call ends the presentation: your direction of it ended, and it goes on".to_string())
}

/// The chat user who posts an MCP client's approval cards in `room_id`: the profile's of the room's live presenter.
pub(crate) fn card_sender(facade: &EntityFacade, room_id: &str) -> Option<String> {
    let found = (|| -> Result<Option<String>, LibError> {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let calls = facade
            .find("moqui.call.CallSession")?
            .eq("chatRoomId", Value::string(room_id))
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
                let chat_user = one(
                    facade,
                    "moqui.agent.AgentDefinition",
                    "agentId",
                    &text(session, "agentId"),
                )?
                .map(|profile| text(&profile, "chatUserId"))
                .filter(|user| !user.is_empty());
                if chat_user.is_some() {
                    return Ok(chat_user);
                }
            }
        }
        Ok(None)
    })();
    found.unwrap_or_else(|err| {
        tracing::error!("Assist presenter: the card sender of room {room_id} could not be read: {err}");
        None
    })
}
