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

//! The presenter in its call (plans/archive/Assist-Presenter.md §2.4, §2.10, §2.11): the agent's membership of the
//! call's room, its CltBrowser leg and the call tab the worker opens after the start commits, the `browser` stage, the
//! notice every leg gets, a stage taken or a leg gone, and the automatic stops.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::services::{end_row, in_context, one, text};
use super::{presenter, SESSION};

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        register_services,
        ..moqui_core::extension::Extension::EMPTY
    }
}

fn register_services(map: &mut BTreeMap<&'static str, moqui_core::extension::RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, stage_lost)?;
    moqui_core::rust_service!(map, leg_left)?;
    moqui_core::rust_service!(map, rebound)?;
    moqui_core::rust_service!(map, stage_freed)?;
    Ok(())
}

/// The call tab's page in the comms app (the call client's presenter page).
pub(crate) const CALL_PAGE: &str = "/qapps/BasicComms/Calls/PresenterCall";
/// How long the call tab may take to open, join and capture.
const CALL_WAIT: Duration = Duration::from_secs(90);
/// How often the automatic stops are checked.
const CHECK_EVERY: Duration = Duration::from_secs(60);

fn call_service(name: &str, parameters: BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let out = moqui_core::service::sync(name, &parameters)?;
    let errors = ExecutionContext::with_current(|ec| {
        let errors = ec.message().errors().join("; ");
        ec.message().clear_errors();
        errors
    })
    .unwrap_or_default();
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(LibError::new(errors))
    }
}

fn param(name: &str, value: impl Into<String>) -> (String, Value) {
    (name.to_string(), Value::string(value.into()))
}

/// The profile's chat user as an agent member of the room, added by the host (whose right to add members decides).
pub(crate) fn ensure_member(facade: &EntityFacade, room: &str, chat_user: &str) -> Result<(), String> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let member = facade
        .find("moqui.chat.ChatRoomMember")
        .and_then(|find| {
            find.eq("chatRoomId", Value::string(room))
                .eq("userId", Value::string(chat_user))
                .use_cache(false)
                .one()
        })
        .map_err(|err| err.to_string())?;
    if member
        .as_ref()
        .is_some_and(|m| text(m, "roleEnumId") == "CmrAgent" && text(m, "leftDate").is_empty())
    {
        return Ok(());
    }
    drop(_authz);
    // as the host: the room's own rules decide whether they may add a member
    let parameters = BTreeMap::from([
        param("chatRoomId", room),
        param("userId", chat_user),
        param("roleEnumId", "CmrAgent"),
        param("agentRef", "org.moqui.agent.AgentServices.handle#ChatMessage"),
    ]);
    let added = moqui_core::service::sync("org.moqui.chat.ChatServices.add#Member", &parameters);
    let errors = ExecutionContext::with_current(|ec| {
        let errors = ec.message().errors().join("; ");
        ec.message().clear_errors();
        errors
    })
    .unwrap_or_default();
    match added {
        Ok(_) if errors.is_empty() => Ok(()),
        Ok(_) => Err(errors),
        Err(err) => Err(err.to_string()),
    }
}

/// The CltBrowser leg of the profile's chat user in the call.
pub(crate) fn join_leg(call_id: &str, chat_user: &str) -> Result<String, LibError> {
    let out = call_service(
        "org.moqui.call.CallAgentServices.join#BrowserLeg",
        BTreeMap::from([param("callSessionId", call_id), param("agentUserId", chat_user)]),
    )?;
    out.get("callLegId")
        .map(moqui_lib::object::to_plain_string)
        .filter(|leg| !leg.is_empty())
        .ok_or_else(|| LibError::new("the presenter's call leg was not made"))
}

/// After the start commits: the worker opens the call tab, which joins and captures the content tab; then the leg takes
/// the stage and the session is live. A failure ends the session (`callFailed`).
pub(crate) fn on_air_after_commit(
    facade: &EntityFacade,
    factory: &Arc<ExecutionContextFactory>,
    session_id: &str,
    key: String,
) {
    let factory = Arc::clone(factory);
    let session_id = session_id.to_string();
    let go = move || {
        let spawned = std::thread::Builder::new()
            .name("moqui-presenter-call".to_string())
            .spawn(move || {
                on_air(&factory, &session_id, &key);
            });
        if let Err(err) = spawned {
            tracing::error!("Assist presenter: the call tab's thread did not start: {err}");
        }
    };
    match facade.transactions_for(SESSION) {
        Ok(tx) if tx.in_transaction() => {
            if let Err(err) = tx.on_commit(go) {
                tracing::error!("Assist presenter: the call tab was not scheduled: {err}");
            }
        }
        _ => go(),
    }
}

fn on_air(factory: &Arc<ExecutionContextFactory>, session_id: &str, key: &str) {
    let Some(presenter) = presenter() else {
        return;
    };
    let session = match in_context(factory, |facade| one(facade, SESSION, "presenterSessionId", session_id)) {
        Ok(Some(session)) => session,
        _ => return,
    };
    let path = format!(
        "{CALL_PAGE}?callSessionId={}&callLegId={}&presenterSessionId={}",
        text(&session, "callSessionId"),
        text(&session, "callLegId"),
        session_id
    );
    let message = json!({
        "type": "call", "session": session_id, "path": path, "key": key, "signIn": "/presenter/signin",
        "audio": text(&session, "tabAudio") == "Y",
    });
    let reply = presenter.request(&text(&session, "workerId"), message, CALL_WAIT);
    let done = in_context(factory, |facade| {
        let ok = reply
            .as_ref()
            .is_ok_and(|reply| reply.get("ok").and_then(Json::as_bool) == Some(true));
        if !ok {
            let why = match &reply {
                Ok(reply) => reply
                    .get("message")
                    .and_then(Json::as_str)
                    .unwrap_or("refused")
                    .to_string(),
                Err(err) => err.clone(),
            };
            tracing::warn!("Assist presenter {session_id}: the call tab did not start: {why}");
            if end_row(facade, session_id, "callFailed")? {
                super::services::end_on_worker(&session);
            }
            return Ok(());
        }
        let Some(mut row) = one(facade, SESSION, "presenterSessionId", session_id)? else {
            return Ok(());
        };
        if text(&row, "statusId") != "AgpnStarting" {
            return Ok(());
        }
        let presented = present(&text(&row, "callLegId"));
        row.set(
            "statusId",
            Value::string(if presented { "AgpnLive" } else { "AgpnPaused" }),
        );
        row.set(
            "pauseReason",
            if presented {
                Value::Null
            } else {
                Value::string("stageTaken")
            },
        );
        row.update(facade)?;
        notify(facade, &row);
        Ok(())
    });
    if let Err(err) = done {
        tracing::error!("Assist presenter {session_id}: going live failed: {err}");
    }
}

/// The leg takes the stage unless another presenter holds it.
pub(crate) fn present(leg: &str) -> bool {
    if leg.is_empty() {
        return false;
    }
    match call_service(
        "org.moqui.call.CallAgentServices.present#BrowserLeg",
        BTreeMap::from([param("callLegId", leg)]),
    ) {
        Ok(out) => matches!(out.get("presented"), Some(Value::Bool(true))),
        Err(err) => {
            tracing::warn!("Assist presenter: leg {leg} did not take the stage: {err}");
            false
        }
    }
}

/// The leg leaves the call (failure tolerant).
pub(crate) fn leave(leg: &str, reason: &str) {
    if leg.is_empty() {
        return;
    }
    if let Err(err) = call_service(
        "org.moqui.call.CallAgentServices.leave#BrowserLeg",
        BTreeMap::from([param("callLegId", leg), param("reason", reason)]),
    ) {
        tracing::debug!("Assist presenter: leg {leg} did not leave: {err}");
    }
}

/// The notice of the session to every leg of its call (failure tolerant).
pub(crate) fn notify(facade: &EntityFacade, session: &EntityValue) {
    let notice = notice_of(facade, session);
    let parameters = BTreeMap::from([
        param("callSessionId", text(session, "callSessionId")),
        param("callLegId", text(session, "callLegId")),
        (
            "guestsView".to_string(),
            Value::Bool(text(session, "guestsView") == "Y"),
        ),
        ("notice".to_string(), moqui_lib::json::from_json(&notice)),
    ]);
    if let Err(err) = call_service("org.moqui.call.CallAgentServices.notice#Presenter", parameters) {
        tracing::debug!(
            "Assist presenter {}: notice not sent: {err}",
            text(session, "presenterSessionId")
        );
    }
}

/// The notice's fields (the call client's banner, and whether the panel shows): every leg of the call gets them,
/// guests included, so they say nothing of the requests, the acts or the content tab's page.
pub(crate) fn notice_of(facade: &EntityFacade, session: &EntityValue) -> Json {
    let state = match text(session, "statusId").as_str() {
        "AgpnLive" => "live",
        "AgpnPaused" => "paused",
        "AgpnEnded" => "ended",
        _ => "starting",
    };
    let profile = one(
        facade,
        "moqui.agent.AgentDefinition",
        "agentId",
        &text(session, "agentId"),
    )
    .ok()
    .flatten();
    let account = profile
        .as_ref()
        .and_then(|profile| {
            one(
                facade,
                "moqui.security.UserAccount",
                "userId",
                &text(profile, "runAsUserId"),
            )
            .ok()
            .flatten()
        })
        .map(|user| {
            Some(text(&user, "userFullName"))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| text(&user, "username"))
        })
        .unwrap_or_default();
    let session_id = text(session, "presenterSessionId");
    json!({
        "presenterSessionId": session_id,
        "state": state,
        "agentName": profile.as_ref().map(|p| text(p, "agentName")).unwrap_or_default(),
        "account": account,
        "externalWeb": text(session, "externalWeb") == "Y",
        "guestsView": text(session, "guestsView") == "Y",
        "tabAudio": text(session, "tabAudio") == "Y",
        "agentMayResize": text(session, "agentMayResize") == "Y",
        "capRaised": text(session, "capRaised") == "Y",
        "size": text(session, "size"),
        "pauseReason": text(session, "pauseReason"),
        "callLegId": text(session, "callLegId"),
        // who sees the panel; the panel's data is get#PresenterPanel's, so a guest never gets the requests or the acts
        "directors": super::direct::directors(facade, &session_id),
        // a change the panel fetches again for (each notice is one: a request, an ask, a director, a page, a pause)
        "rev": moqui_core::user::now_millis(),
        // nobody presents: a presenter paused because its stage was taken may take it back (Present again)
        "stageFree": stage_free(facade, &text(session, "callSessionId")),
    })
}

/// Whether nobody presents in the call (its stage has no leg).
fn stage_free(facade: &EntityFacade, call_id: &str) -> bool {
    let Ok(Some(call)) = one(facade, "moqui.call.CallSession", "callSessionId", call_id) else {
        return false;
    };
    serde_json::from_str::<Json>(&text(&call, "stageStateJson"))
        .ok()
        .and_then(|stage| stage.get("callLegId").and_then(Json::as_str).map(str::to_string))
        .is_none_or(|leg| leg.is_empty())
}

/// `stageLost#Presenter` (internal, from CallStage after the commit): the presenter's stage was stopped or taken; the
/// presenter pauses and its running request is cancelled.
pub(crate) fn stage_lost(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> super::services::Out {
    let leg = parameters
        .get("callLegId")
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default();
    let reason = parameters
        .get("reason")
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let Some(mut session) = one(facade, SESSION, "callLegId", &leg)? else {
        return Ok(BTreeMap::new());
    };
    if text(&session, "statusId") != "AgpnLive" {
        return Ok(BTreeMap::new());
    }
    session.set("statusId", Value::string("AgpnPaused"));
    session.set(
        "pauseReason",
        Value::string(if reason == "stop" { "stopped" } else { "stageTaken" }),
    );
    session.update(facade)?;
    super::services::cancel_running(facade, &text(&session, "presenterSessionId"))?;
    notify(facade, &session);
    Ok(BTreeMap::new())
}

/// `rebound#Presenter` (internal, from Calls.js after the commit): the call tab connected again, which ended its stage;
/// a live presenter takes it again, or pauses when another presenter took it meanwhile.
pub(crate) fn rebound(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> super::services::Out {
    let leg = parameters
        .get("callLegId")
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let Some(mut session) = one(facade, SESSION, "callLegId", &leg)? else {
        return Ok(BTreeMap::new());
    };
    if text(&session, "statusId") != "AgpnLive" || present(&leg) {
        return Ok(BTreeMap::new());
    }
    session.set("statusId", Value::string("AgpnPaused"));
    session.set("pauseReason", Value::string("stageTaken"));
    session.update(facade)?;
    super::services::cancel_running(facade, &text(&session, "presenterSessionId"))?;
    notify(facade, &session);
    Ok(BTreeMap::new())
}

/// `stageFreed#Presenter` (internal, from CallStage after the commit): another presenter's stage ended; a presenter
/// paused because it was taken tells its hosts (the notice's `stageFree`), who may take it back with Present again.
pub(crate) fn stage_freed(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> super::services::Out {
    let call = parameters
        .get("callSessionId")
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let sessions = facade
        .find(SESSION)?
        .eq("callSessionId", Value::string(&call))
        .eq("statusId", Value::string("AgpnPaused"))
        .eq("pauseReason", Value::string("stageTaken"))
        .use_cache(false)
        .list()?;
    for session in sessions.values() {
        notify(facade, session);
    }
    Ok(BTreeMap::new())
}

/// `legLeft#Presenter` (internal, from Calls.js after the commit): the call tab's leg left (a host removed it, its
/// socket was lost, the call ended, the call was merged into another); the session ends.
pub(crate) fn leg_left(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> super::services::Out {
    let leg = parameters
        .get("callLegId")
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default();
    let reason = parameters
        .get("reason")
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    if let Some(session) = one(facade, SESSION, "callLegId", &leg)? {
        let why = match reason.as_str() {
            "CerRemoved" => "removed",
            "CerMerged" => "merged",
            _ => "legLeft",
        };
        if end_row(facade, &text(&session, "presenterSessionId"), why)? {
            super::services::end_on_worker(&session);
        }
    }
    Ok(BTreeMap::new())
}

/// Check the automatic stops every minute on this node's sessions (§2.11).
pub(crate) fn start_checks(factory: &Arc<ExecutionContextFactory>) {
    let factory = Arc::downgrade(factory);
    crate::edge::handle().spawn(async move {
        let mut every = tokio::time::interval(CHECK_EVERY);
        every.tick().await;
        loop {
            every.tick().await;
            let Some(factory) = factory.upgrade() else {
                return;
            };
            let _ = tokio::task::spawn_blocking(move || {
                if let Err(err) = in_context(&factory, |facade| check(&factory, facade)) {
                    tracing::error!("Assist presenter: the automatic stops were not checked: {err}");
                }
            })
            .await;
        }
    });
}

fn minutes_since(row: &EntityValue, field: &str) -> Option<i64> {
    let at = row
        .get(field)
        .filter(|value| !value.is_null())
        .and_then(moqui_core::user::value_millis)?;
    Some((moqui_core::user::now_millis() - at) / 60_000)
}

/// One pass: a session ends when the presenter is turned off, its call ended, it ran its longest, it sat idle, or no
/// host was in the call for long; it pauses while no host is in the call and goes on when one is back.
fn check(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade) -> Result<(), LibError> {
    let node = super::own_node(factory);
    let rows = facade
        .find(SESSION)?
        .eq("ownerInstanceId", Value::string(&node))
        .condition(moqui_core::entity::Condition::not_equals(
            "statusId",
            Value::string("AgpnEnded"),
        ))
        .use_cache(false)
        .list()?;
    let setting = |name: &str, default: u64| i64::try_from(super::setting_number(name, default)).unwrap_or(i64::MAX);
    for session in rows.values() {
        let id = text(session, "presenterSessionId");
        // an MCP client's hold with no call for mcp-hold-minutes lets the queue go on
        if let Err(err) = super::control::let_go_lapsed(factory, facade, &id) {
            tracing::error!("Assist presenter {id}: its lapsed MCP holds were not let go: {err}");
        }
        // a request whose run ended unseen does not hold the queue
        if let Err(err) = super::services::settle_orphaned(factory, facade, &id) {
            tracing::error!("Assist presenter {id}: its orphaned requests were not settled: {err}");
        }
        let call = one(
            facade,
            "moqui.call.CallSession",
            "callSessionId",
            &text(session, "callSessionId"),
        )?;
        let host_in = call
            .as_ref()
            .is_some_and(|call| host_in_call(facade, call).unwrap_or(true));
        let reason = if !super::enabled() {
            Some("presenterOff")
        } else if call.as_ref().is_none_or(|call| text(call, "statusId") == "CssEnded") {
            Some("callEnded")
        } else if minutes_since(session, "startDate").is_some_and(|m| m >= setting("max-minutes", 240)) {
            Some("maxMinutes")
        } else if minutes_since(session, "lastRequestDate")
            .or_else(|| minutes_since(session, "startDate"))
            .is_some_and(|m| m >= setting("idle-minutes", 30))
        {
            Some("idle")
        } else if !host_in && minutes_since(session, "lastHostDate").is_some_and(|m| m >= setting("no-host-minutes", 5))
        {
            Some("noHost")
        } else {
            None
        };
        if let Some(reason) = reason {
            if end_row(facade, &id, reason)? {
                super::services::end_on_worker(session);
            }
            continue;
        }
        let mut row = session.clone();
        let status = text(&row, "statusId");
        if host_in {
            row.set(
                "lastHostDate",
                moqui_core::user::stamp_value(moqui_core::user::now_millis()),
            );
            if status == "AgpnPaused" && text(&row, "pauseReason") == "noHost" {
                row.set("statusId", Value::string("AgpnLive"));
                row.set("pauseReason", Value::Null);
                row.update(facade)?;
                notify(facade, &row);
                super::services::start_next(factory, facade, &id);
                continue;
            }
            row.update(facade)?;
        } else if status == "AgpnLive" {
            row.set("statusId", Value::string("AgpnPaused"));
            row.set("pauseReason", Value::string("noHost"));
            row.update(facade)?;
            super::services::cancel_running(facade, &id)?;
            notify(facade, &row);
        }
    }
    // the sessions ended lately, here or on another node whose ask did not come: their browsers close (the worker
    // answers an ended one as not found)
    let since = moqui_core::user::stamp_value(moqui_core::user::now_millis() - 2 * CHECK_EVERY.as_millis() as i64);
    let ended = facade
        .find(SESSION)?
        .eq("ownerInstanceId", Value::string(&node))
        .eq("statusId", Value::string("AgpnEnded"))
        .condition(moqui_core::entity::Condition::greater("endDate", since))
        .use_cache(false)
        .list()?;
    for session in ended.values() {
        super::services::end_on_worker(session);
    }
    Ok(())
}

/// Whether a host of the call has an answered leg of their own in it.
fn host_in_call(facade: &EntityFacade, call: &EntityValue) -> Result<bool, LibError> {
    let call_id = text(call, "callSessionId");
    let hosts = facade
        .find("moqui.call.CallParticipant")?
        .eq("callSessionId", Value::string(&call_id))
        .eq("roleEnumId", Value::string("CprHost"))
        .eq("admissionStatusId", Value::string("CasAdmitted"))
        .use_cache(false)
        .list()?;
    for host in hosts.values() {
        let legs = facade
            .find("moqui.call.CallLeg")?
            .eq("callParticipantId", Value::string(text(host, "callParticipantId")))
            .eq("statusId", Value::string("ClsAnswered"))
            .use_cache(false)
            .count()?;
        if legs > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}
