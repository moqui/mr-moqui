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
//! from the panel, or one whose hold a pause cancelled) holds it with a new request, taken with the session's row
//! locked. Every call checks that the caller still directs the session ([`super::direct::may_direct`]; a hold of one
//! who no longer does is let go) and keeps the session from its idle stop; a hold with no call for
//! `calls/presenter@mcp-hold-minutes` is let go too, so a client that went away does not hold the queue. `stop` is a
//! host's (or an AgentAdmin's) `end#PresenterSession`, with or without a hold; a director's stop lets go of theirs.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{Condition, EntityFacade, EntityValue};
use moqui_core::service::call::{sync_with_owned, CallOptions};
use moqui_core::transaction::TransactionAttribute;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value};
use moqui_llm::presenter::{Control, ControlStart};

use super::services::{self, one, text};
use super::{REQUEST, SESSION};

/// How a request an MCP client holds a session by is keyed (its `agentRunId`): never a run's id.
pub(crate) const KEY_PREFIX: &str = "mcp:";

/// How long a start waits for the session to go live (its call tab joining the call).
const LIVE_WAIT: Duration = Duration::from_secs(15);

/// What the panel shows of an MCP client's request.
const REQUEST_TEXT: &str = "Directed by an MCP client";

const NOT_FOUND: &str = "Presenter not found";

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

/// A failure the client is not told the details of: logged, answered with `said`.
fn logged(err: &dyn std::fmt::Display, said: &str) -> String {
    tracing::error!("Assist presenter: an MCP client's call failed: {err}");
    said.to_string()
}

fn failed(err: &LibError) -> String {
    logged(err, "the presenter could not be read")
}

/// The errors a service call added to the message facade since `mark`, taken out of it.
fn errors_since(mark: Option<moqui_core::context::ErrorMark>) -> Vec<String> {
    ExecutionContext::with_current(|ec| mark.map(|mark| ec.message().take_errors_since(mark)))
        .flatten()
        .unwrap_or_default()
}

/// `start`: `start#PresenterSession` as the caller (its own checks: a host of the call, the profile's use, the call's
/// encryption and room, a worker), then the caller's hold.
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
    // the service's own checks decide, as for the call's Present (Calls.xml, in a transaction of its own); its
    // artifact is the call screen's, not the caller's
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    let out = sync_with_owned(
        "org.moqui.agent.PresenterServices.start#PresenterSession",
        parameters,
        &CallOptions {
            disable_authz: true,
            require_new_transaction: Some(true),
            ..CallOptions::default()
        },
    )
    .map_err(|err| logged(&err, "The presenter could not start"))?;
    let errors = errors_since(mark);
    let session_id = out.get("presenterSessionId").map(to_plain_string).unwrap_or_default();
    if session_id.is_empty() || !errors.is_empty() {
        // the service's refusals are said to the person who asked, as the panel shows them
        return Err(if errors.is_empty() {
            "The presenter did not start".to_string()
        } else {
            errors.join("; ")
        });
    }
    let request = match take_hold(&facade, &session_id, &user, true) {
        Ok(Ok(request)) => request,
        Ok(Err(why)) => return Err(why),
        Err(err) => {
            // a presenter no client holds is ended, not left in the call for no one
            tracing::error!("Assist presenter {session_id}: the MCP client's hold was not taken: {err}");
            match services::end_row(&facade, &session_id, "startFailed") {
                Ok(true) => {
                    if let Ok(Some(session)) = one(&facade, SESSION, "presenterSessionId", &session_id) {
                        services::end_on_worker(&session);
                    }
                }
                Ok(false) => {}
                Err(err) => tracing::error!("Assist presenter {session_id}: it was not ended: {err}"),
            }
            return Err("The presenter started but could not be held, so it was ended".to_string());
        }
    };
    wait_live(factory, &facade, &request, &session_id, LIVE_WAIT)
}

/// The control of a started session once it is no longer starting, or after `wait` (still starting); a session that
/// ended meanwhile is a failure, and its hold is let go.
pub(crate) fn wait_live(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    request: &EntityValue,
    session_id: &str,
    wait: Duration,
) -> Result<Control, String> {
    let deadline = Instant::now() + wait;
    loop {
        let session = one(facade, SESSION, "presenterSessionId", session_id).map_err(|err| failed(&err))?;
        let status = session.as_ref().map(|row| text(row, "statusId")).unwrap_or_default();
        match session {
            Some(session) if status != "AgpnEnded" && (status != "AgpnStarting" || Instant::now() >= deadline) => {
                return control_of(factory, facade, request, &session).map_err(|err| failed(&err));
            }
            Some(_) if status == "AgpnStarting" => std::thread::sleep(Duration::from_millis(250)),
            ended => {
                let reason = ended.map(|row| text(&row, "endReason")).unwrap_or_default();
                if let Err(err) = let_go(factory, facade, request, None) {
                    tracing::error!("Assist presenter {session_id}: the hold of an ended start was not let go: {err}");
                }
                return Err(format!("The presenter ended as it started ({reason})"));
            }
        }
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

/// A new hold of `user` on the session, taken with its row locked in a transaction of its own: refused when a request
/// runs or waits in its queue, when (unless `starting`, which takes any session not ended) it is not live, and for
/// `calls/presenter@mcp-hold-minutes` after a host cancelled this user's hold on it.
pub(crate) fn take_hold(
    facade: &EntityFacade,
    session_id: &str,
    user: &str,
    starting: bool,
) -> Result<Result<EntityValue, String>, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    facade
        .transactions_for(SESSION)?
        .run(TransactionAttribute::ForceNew, None, || {
            let Some(session) = facade
                .find(SESSION)?
                .eq("presenterSessionId", Value::string(session_id))
                .for_update(true)
                .use_cache(false)
                .one()?
            else {
                return Ok(Err(NOT_FOUND.to_string()));
            };
            let status = text(&session, "statusId");
            if starting && status == "AgpnEnded" {
                return Ok(Err(format!(
                    "The presenter ended as it started ({})",
                    text(&session, "endReason")
                )));
            }
            let open = if starting {
                status != "AgpnEnded"
            } else {
                status == "AgpnLive"
            };
            if !open {
                return Ok(Err(format!(
                    "The presenter is not live ({status}), so it takes no direction now: a host resumes it"
                )));
            }
            let busy = facade
                .find(REQUEST)?
                .eq("presenterSessionId", Value::string(session_id))
                .condition(Condition::is_in(
                    "statusId",
                    vec![Value::string("AgpqQueued"), Value::string("AgpqRunning")],
                ))
                .use_cache(false)
                .count()?;
            if busy > 0 {
                return Ok(Err(
                    "The presenter is working on the call's requests; ask again when its queue is empty".to_string(),
                ));
            }
            let cancelled = facade
                .find(REQUEST)?
                .eq("presenterSessionId", Value::string(session_id))
                .eq("requestedByUserId", Value::string(user))
                .eq("statusId", Value::string("AgpqCancelled"))
                .condition(Condition::like("agentRunId", Value::string(format!("{KEY_PREFIX}%"))))
                .condition(Condition::is_not_null("decidedByUserId"))
                // a host who cancelled their own hold is not kept out by it
                .condition(Condition::not_equals("decidedByUserId", Value::string(user)))
                .condition(Condition::greater("endDate", hold_cutoff()))
                .use_cache(false)
                .count()?;
            if cancelled > 0 {
                return Ok(Err(
                    "A host of the call cancelled your direction of this presenter; ask the host, or try again later"
                        .to_string(),
                ));
            }
            let request_id = super::direct::add_request(facade, session_id, user, REQUEST_TEXT, None, "AgpqRunning")?;
            let mut row = one(facade, REQUEST, "presenterRequestId", &request_id)?
                .ok_or_else(|| LibError::new("the request was not kept"))?;
            row.set("agentRunId", Value::string(format!("{KEY_PREFIX}{request_id}")));
            row.set("startDate", now());
            row.set("lastCallDate", now());
            row.update(facade)?;
            Ok(Ok(row))
        })
}

fn control_of(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    request: &EntityValue,
    session: &EntityValue,
) -> Result<Control, LibError> {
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
        origin: super::server_origin(),
        local: super::route::is_owner(factory, session),
    })
}

/// Let go of a hold, only while it still runs (and, for a lapse, `before` a cutoff, only while its last call is still
/// before it): its request done, and the session's queue goes on. Answers whether it was let go here.
fn let_go(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    request: &EntityValue,
    before: Option<Value>,
) -> Result<bool, LibError> {
    let moved = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let mut find = facade
            .find(REQUEST)?
            .eq("presenterRequestId", Value::string(text(request, "presenterRequestId")))
            .eq("statusId", Value::string("AgpqRunning"));
        if let Some(before) = before {
            // a hold with no call yet lapses from its start, as lapsed() reads it
            find = find.condition(Condition::or(vec![
                Condition::less("lastCallDate", before.clone()),
                Condition::and(vec![
                    Condition::is_null("lastCallDate"),
                    Condition::less("startDate", before),
                ]),
            ]));
        }
        find.update_all([
            ("statusId".to_string(), Value::string("AgpqDone")),
            ("endDate".to_string(), now()),
            ("outcome".to_string(), Value::string("let go")),
        ])?
    };
    if moved > 0 {
        services::start_next(factory, facade, &text(request, "presenterSessionId"));
    }
    Ok(moved > 0)
}

/// `calls/presenter@mcp-hold-minutes` before now: a hold whose last call is before it has lapsed.
fn hold_cutoff() -> Value {
    let minutes = i64::try_from(super::setting_number("mcp-hold-minutes", 5)).unwrap_or(i64::MAX);
    moqui_core::user::stamp_value(moqui_core::user::now_millis() - minutes.saturating_mul(60_000))
}

/// Whether the hold's last call is older than `calls/presenter@mcp-hold-minutes`.
fn lapsed(request: &EntityValue) -> bool {
    let minutes = i64::try_from(super::setting_number("mcp-hold-minutes", 5)).unwrap_or(i64::MAX);
    let last = request
        .get("lastCallDate")
        .filter(|value| !value.is_null())
        .or_else(|| request.get("startDate"))
        .and_then(moqui_core::user::value_millis);
    last.is_some_and(|at| moqui_core::user::now_millis() - at >= minutes.saturating_mul(60_000))
}

/// The presenter `user` directs over MCP: their hold on the session `named` (else their only one), or (with `take`) a
/// new hold on a live session they direct whose queue is empty. They must still direct it.
pub(crate) fn control(
    factory: &Arc<ExecutionContextFactory>,
    user: &str,
    named: Option<&str>,
    take: bool,
) -> Result<Control, String> {
    let facade = factory.entity().ok_or("the presenter could not be read")?;
    if user.is_empty() || user != me() {
        return Err("the presenter is directed only as the signed-in caller".to_string());
    }
    let found = (|| -> Result<Result<(EntityValue, EntityValue), String>, LibError> {
        let held = held_requests(factory, &facade, user, named)?;
        let (request, session) = match held.as_slice() {
            [one_held] => {
                let session = one(
                    &facade,
                    SESSION,
                    "presenterSessionId",
                    &text(one_held, "presenterSessionId"),
                )?;
                let Some(session) = session else {
                    return Ok(Err(NOT_FOUND.to_string()));
                };
                // one who no longer directs it (a host no more, a director revoked or out of the call) lets go
                if !super::direct::may_direct(&facade, &session, user)? {
                    let_go(factory, &facade, one_held, None)?;
                    return Ok(Err(NOT_FOUND.to_string()));
                }
                (one_held.clone(), session)
            }
            [] if !take => return Ok(Err("You hold no presenter now".to_string())),
            [] => match free_session(&facade, user, named)? {
                Ok(session) => match take_hold(&facade, &text(&session, "presenterSessionId"), user, false)? {
                    Ok(request) => (request, session),
                    Err(why) => return Ok(Err(why)),
                },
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
        // a client at work keeps its hold, and the session from its idle stop, as a request does
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let mut request = request;
        request.set("lastCallDate", now());
        request.update(&facade)?;
        let mut kept = session.clone();
        kept.set("lastRequestDate", now());
        kept.update(&facade)?;
        Ok(Ok((request, session)))
    })()
    .map_err(|err| failed(&err))?;
    let (request, session) = found?;
    control_of(factory, &facade, &request, &session).map_err(|err| failed(&err))
}

/// The holds `user` has over MCP (of `named` only, when given), newest first: a lapsed one, and all but the newest of
/// one session, are let go.
fn held_requests(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    user: &str,
    named: Option<&str>,
) -> Result<Vec<EntityValue>, LibError> {
    let rows = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let mut find = facade
            .find(REQUEST)?
            .eq("requestedByUserId", Value::string(user))
            .eq("statusId", Value::string("AgpqRunning"))
            .condition(Condition::like("agentRunId", Value::string(format!("{KEY_PREFIX}%"))));
        if let Some(named) = named {
            find = find.eq("presenterSessionId", Value::string(named));
        }
        find.order_by("requestDate", true)
            .use_cache(false)
            .list()?
            .values()
            .to_vec()
    };
    let mut kept: Vec<EntityValue> = Vec::new();
    for row in rows {
        let duplicate = kept
            .iter()
            .any(|held| text(held, "presenterSessionId") == text(&row, "presenterSessionId"));
        if duplicate {
            let_go(factory, facade, &row, None)?;
        } else if !(lapsed(&row) && let_go(factory, facade, &row, Some(hold_cutoff()))?) {
            kept.push(row);
        }
    }
    Ok(kept)
}

/// The sessions not ended (the one `named` only, when given) that `keep` takes.
fn sessions_where(
    facade: &EntityFacade,
    named: Option<&str>,
    mut keep: impl FnMut(&EntityValue) -> Result<bool, LibError>,
) -> Result<Vec<EntityValue>, LibError> {
    let sessions: Vec<EntityValue> = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let mut find = facade
            .find(SESSION)?
            .condition(Condition::not_equals("statusId", Value::string("AgpnEnded")));
        if let Some(named) = named {
            find = find.eq("presenterSessionId", Value::string(named));
        }
        find.use_cache(false).list()?.values().to_vec()
    };
    let mut kept = Vec::new();
    for session in sessions {
        if keep(&session)? {
            kept.push(session);
        }
    }
    Ok(kept)
}

/// One of `sessions` for the client, or why not.
fn the_one(sessions: Vec<EntityValue>, named: Option<&str>, none: &str) -> Result<EntityValue, String> {
    let mut sessions = sessions;
    match sessions.len() {
        1 => Ok(sessions.remove(0)),
        0 if named.is_some() => Err(NOT_FOUND.to_string()),
        0 => Err(none.to_string()),
        _ => {
            let ids: Vec<String> = sessions.iter().map(|row| text(row, "presenterSessionId")).collect();
            Err(format!(
                "You direct more than one presenter: pass session, one of {}",
                ids.join(", ")
            ))
        }
    }
}

/// The calls `user` is admitted to: only their sessions can be directed (a host or a director in the call).
fn calls_of(facade: &EntityFacade, user: &str) -> Result<std::collections::HashSet<String>, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    Ok(facade
        .find("moqui.call.CallParticipant")?
        .eq("userId", Value::string(user))
        .eq("admissionStatusId", Value::string("CasAdmitted"))
        .use_cache(false)
        .list()?
        .values()
        .iter()
        .map(|row| text(row, "callSessionId"))
        .collect())
}

/// The session `user` may take a new hold on: the one `named`, else their only one, not ended, that they direct.
fn free_session(
    facade: &EntityFacade,
    user: &str,
    named: Option<&str>,
) -> Result<Result<EntityValue, String>, LibError> {
    let calls = calls_of(facade, user)?;
    let directed = sessions_where(facade, named, |session| {
        Ok(calls.contains(&text(session, "callSessionId")) && super::direct::may_direct(facade, session, user)?)
    })?;
    Ok(the_one(
        directed,
        named,
        "You direct no presenter: start one in a call you host with action start",
    ))
}

/// `stop`: a host of the session's call, or an AgentAdmin, ends it through `end#PresenterSession` (the one `named`,
/// else their only one), whoever holds it; one who may not end it lets go of their hold, and it goes on.
pub(crate) fn stop(factory: &Arc<ExecutionContextFactory>, user: &str, named: Option<&str>) -> Result<String, String> {
    let facade = factory.entity().ok_or("the presenter could not be read")?;
    if user.is_empty() || user != me() {
        return Err("the presenter is stopped only as the signed-in caller".to_string());
    }
    let ended_by = (|| -> Result<Result<Option<String>, String>, LibError> {
        let held = held_requests(factory, &facade, user, named)?;
        let holds = |session: &EntityValue| {
            held.iter()
                .any(|request| text(request, "presenterSessionId") == text(session, "presenterSessionId"))
        };
        // with no session named, only the caller's own: one they hold or host (an AgentAdmin reaches any session only
        // by naming it)
        let calls = calls_of(&facade, user)?;
        let candidates = sessions_where(&facade, named, |session| {
            Ok(holds(session)
                || match named {
                    Some(_) => services::controls(&facade, session, user)?,
                    None => {
                        calls.contains(&text(session, "callSessionId"))
                            && super::direct::is_host(&facade, session, user)?
                    }
                })
        })?;
        let session = match the_one(candidates, named, "You direct no presenter to stop") {
            Ok(session) => session,
            Err(why) => return Ok(Err(why)),
        };
        let session_id = text(&session, "presenterSessionId");
        if !super::services::controls(&facade, &session, user)? {
            for request in held
                .iter()
                .filter(|request| text(request, "presenterSessionId") == session_id)
            {
                let_go(factory, &facade, request, None)?;
            }
            return Ok(Ok(None));
        }
        Ok(Ok(Some(session_id)))
    })()
    .map_err(|err| failed(&err))?;
    let Some(session_id) = ended_by? else {
        return Ok(
            "Only a host of the call ends the presentation: your direction of it ended, and it goes on.".to_string(),
        );
    };
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    let out = sync_with_owned(
        "org.moqui.agent.PresenterServices.end#PresenterSession",
        BTreeMap::from([("presenterSessionId".to_string(), Value::string(&session_id))]),
        &CallOptions {
            disable_authz: true,
            require_new_transaction: Some(true),
            ..CallOptions::default()
        },
    )
    .map_err(|err| logged(&err, "The presentation could not be ended"))?;
    let errors = errors_since(mark);
    if errors.is_empty()
        && out
            .get("reasonCode")
            .is_none_or(|reason| to_plain_string(reason).is_empty())
    {
        Ok(format!("The presentation ended (session {session_id})."))
    } else {
        Err(if errors.is_empty() {
            "The presentation could not be ended".to_string()
        } else {
            errors.join("; ")
        })
    }
}

/// The minute check's part (`super::call`): the holds of `session_id` with no call for `mcp-hold-minutes` are let go.
pub(crate) fn let_go_lapsed(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    session_id: &str,
) -> Result<(), LibError> {
    let rows = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade
            .find(REQUEST)?
            .eq("presenterSessionId", Value::string(session_id))
            .eq("statusId", Value::string("AgpqRunning"))
            .condition(Condition::like("agentRunId", Value::string(format!("{KEY_PREFIX}%"))))
            .use_cache(false)
            .list()?
            .values()
            .to_vec()
    };
    for row in rows.iter().filter(|row| lapsed(row)) {
        let_go(factory, facade, row, Some(hold_cutoff()))?;
    }
    Ok(())
}

/// The chat user who posts an MCP client's approval cards in `room_id`: the profile's of the room's live presenter.
pub(crate) fn card_sender(facade: &EntityFacade, room_id: &str) -> Option<String> {
    let found = (|| -> Result<Option<String>, LibError> {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let calls = facade
            .find("moqui.call.CallSession")?
            .eq("chatRoomId", Value::string(room_id))
            .condition(Condition::not_equals("statusId", Value::string("CssEnded")))
            .use_cache(false)
            .list()?;
        for call in calls.values() {
            let sessions = facade
                .find(SESSION)?
                .eq("callSessionId", Value::string(text(call, "callSessionId")))
                .condition(Condition::not_equals("statusId", Value::string("AgpnEnded")))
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

#[cfg(test)]
#[path = "control_tests.rs"]
mod tests;
