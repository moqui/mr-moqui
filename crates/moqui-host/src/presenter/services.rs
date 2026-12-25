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

//! `org.moqui.agent.PresenterServices` (plans/archive/Assist-Presenter.md §2.1, §2.6, §2.11): a presenter session's
//! start and its controls, its requests in order, the admin list, and the content tab's sign-in; and the hooks of
//! presenter runs, which end a request and start the next. A refusal adds an error and answers a `reasonCode`.

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::extension::RustServiceFn;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use moqui_llm::browser::BrowserSize;
use moqui_llm::run::observe::RunEvents;
use serde_json::{json, Value as Json};

use super::{presenter, Settings, REQUEST, SESSION, START_WAIT};

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        register_services,
        ..moqui_core::extension::Extension::EMPTY
    }
}

fn register_services(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, start_presenter_session)?;
    moqui_core::rust_service!(map, claim_presenter_session)?;
    moqui_core::rust_service!(map, end_presenter_session)?;
    moqui_core::rust_service!(map, pause_presenter_session)?;
    moqui_core::rust_service!(map, resume_presenter_session)?;
    moqui_core::rust_service!(map, update_presenter_session)?;
    moqui_core::rust_service!(map, raise_presenter_cap)?;
    moqui_core::rust_service!(map, request_presenter)?;
    moqui_core::rust_service!(map, get_presenter_profiles)?;
    moqui_core::rust_service!(map, get_presenter_sessions)?;
    moqui_core::rust_service!(map, get_presenter_panel)?;
    moqui_core::rust_service!(map, end_all_presenter_sessions)?;
    moqui_core::rust_service!(map, sign_in_presenter)?;
    moqui_core::rust_service!(map, check_presenter_readiness)?;
    Ok(())
}

pub(crate) type Out = Result<BTreeMap<String, Value>, LibError>;
type Parameters = BTreeMap<String, Value>;

/// How many earlier requests' outcomes a request's context carries.
const EARLIER: i64 = 5;

fn factory() -> Result<Arc<ExecutionContextFactory>, LibError> {
    ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| LibError::new("a presenter service needs an execution context"))
}

fn refuse(reason_code: &str, message: &str) -> Out {
    let message = message.to_string();
    ExecutionContext::with_current(|ec| ec.message().add_error(message));
    Ok(BTreeMap::from([("reasonCode".to_string(), Value::string(reason_code))]))
}

fn param(parameters: &Parameters, key: &str) -> String {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn flag(parameters: &Parameters, key: &str) -> bool {
    matches!(
        param(parameters, key).to_ascii_lowercase().as_str(),
        "y" | "true" | "on" | "1"
    )
}

/// A field of `row` as text, empty when null.
pub(crate) fn text(row: &EntityValue, field: &str) -> String {
    row.get(field)
        .filter(|value| !value.is_null())
        .map(to_plain_string)
        .unwrap_or_default()
}

fn now() -> Value {
    moqui_core::user::stamp_value(moqui_core::user::now_millis())
}

fn me() -> String {
    moqui_core::user::current_user_id().ok().flatten().unwrap_or_default()
}

/// Run `body` in a fresh context of the factory with authorization off (the link's and the hooks' writes).
pub(crate) fn in_context<T>(
    factory: &Arc<ExecutionContextFactory>,
    body: impl FnOnce(&EntityFacade) -> Result<T, LibError>,
) -> Result<T, LibError> {
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let facade = factory.entity().ok_or_else(|| LibError::new("no entity facade"))?;
    body(&facade)
}

pub(crate) fn one(
    facade: &EntityFacade,
    entity: &str,
    field: &str,
    value: &str,
) -> Result<Option<EntityValue>, LibError> {
    if value.is_empty() {
        return Ok(None);
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    facade
        .find(entity)?
        .eq(field, Value::string(value))
        .use_cache(false)
        .one()
}

/// The admitted host participant of `user_id` in the call, if the call is going.
fn host_of(facade: &EntityFacade, call: &EntityValue, user_id: &str) -> Result<bool, LibError> {
    if user_id.is_empty() || text(call, "statusId") == "CssEnded" {
        return Ok(false);
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let found = facade
        .find("moqui.call.CallParticipant")?
        .eq("callSessionId", Value::string(text(call, "callSessionId")))
        .eq("userId", Value::string(user_id))
        .use_cache(false)
        .one()?;
    Ok(found
        .is_some_and(|row| text(&row, "roleEnumId") == "CprHost" && text(&row, "admissionStatusId") == "CasAdmitted"))
}

/// Whether `user_id` may control `session`: a host of its call, or an AgentAdmin.
pub(crate) fn controls(facade: &EntityFacade, session: &EntityValue, user_id: &str) -> Result<bool, LibError> {
    if moqui_core::user::has_permission("AgentAdmin").unwrap_or(false) {
        return Ok(true);
    }
    match one(
        facade,
        "moqui.call.CallSession",
        "callSessionId",
        &text(session, "callSessionId"),
    )? {
        Some(call) => host_of(facade, &call, user_id),
        None => Ok(false),
    }
}

/// Whether `user_id` may pick the profile: `AgentUse`, and its own permission when it names one.
pub(crate) fn may_use(profile: &EntityValue, user_id: &str) -> bool {
    let permitted = |permission: &str| moqui_core::user::user_has_permission(user_id, permission).unwrap_or(false);
    let own = text(profile, "usePermissionId");
    permitted("AgentUse") && (own.is_empty() || permitted(&own))
}

pub(crate) fn presenter_profile(profile: &EntityValue) -> bool {
    text(profile, "disabled") != "Y"
        && text(profile, "surfaces")
            .split(',')
            .any(|surface| surface.trim() == "presenter")
}

/// `start#PresenterSession`.
fn start_presenter_session(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let factory = factory()?;
    if !super::enabled() {
        return refuse("presenterOff", "The Assist presenter is turned off on this server");
    }
    let user = me();
    let call_id = param(parameters, "callSessionId");
    let Some(call) = one(facade, "moqui.call.CallSession", "callSessionId", &call_id)? else {
        return refuse("notFound", "Call not found");
    };
    if !host_of(facade, &call, &user)? {
        return refuse("notFound", "Call not found");
    }
    if text(&call, "encryptionMode") != "dtls-srtp" {
        return refuse(
            "encrypted",
            "The presenter cannot join an end-to-end encrypted call: the server would see what the call keeps from it",
        );
    }
    if text(&call, "chatRoomId").is_empty() {
        return refuse("noRoom", "This call has no chat room for the presenter's requests");
    }
    let Some(profile) = one(
        facade,
        "moqui.agent.AgentDefinition",
        "agentId",
        &param(parameters, "agentId"),
    )?
    .filter(presenter_profile) else {
        return refuse("notFound", "Presenter profile not found");
    };
    if !may_use(&profile, &user) {
        return refuse("notFound", "Presenter profile not found");
    }
    if let Some(problem) = moqui_core::user::view_only_problem(&text(&profile, "runAsUserId"))? {
        return refuse("profile", &format!("The presenter profile cannot be used: {problem}"));
    }
    if flag(parameters, "externalWeb") {
        return refuse("notYet", "External sites are not available to the presenter yet");
    }
    let size_text = param(parameters, "size");
    let size = if size_text.is_empty() {
        BrowserSize::default()
    } else {
        match BrowserSize::parse(&size_text) {
            Some(size) => size,
            None => return refuse("badRequest", &format!("{size_text} is not a size")),
        }
    };
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    if live_session_count(facade, &call_id)? > 0 {
        return refuse("exists", "This call already has a presenter");
    }
    // no worker: none connected (or no presenter in this process, as under `moqui test`), or none with room
    let Some((presenter, worker)) = presenter().and_then(|presenter| {
        let worker = presenter.links.roomiest()?;
        Some((presenter, worker))
    }) else {
        let why = presenter().map_or("no browser worker is connected".to_string(), |p| p.links.why_none());
        return refuse("busy", &format!("No browser worker can take a presenter now: {why}"));
    };
    let size_code = format!("{}x{}x{}", size.width, size.height, size.scale);
    let mut fields = BTreeMap::new();
    for (field, value) in [
        ("callSessionId", call_id.as_str()),
        ("agentId", &text(&profile, "agentId")),
        ("startedByUserId", user.as_str()),
        ("workerId", worker.worker_id.as_str()),
        ("ownerInstanceId", &super::own_node(&factory)),
        ("statusId", "AgpnStarting"),
        ("size", size_code.as_str()),
        ("externalWeb", "N"),
        ("guestsView", if flag(parameters, "guestsView") { "Y" } else { "N" }),
        (
            "agentMayResize",
            if flag(parameters, "agentMayResize") { "Y" } else { "N" },
        ),
    ] {
        fields.insert(field.to_string(), Value::string(value));
    }
    for (field, from) in [("capTokens", "sessionMaxTokens"), ("capCost", "sessionMaxCost")] {
        fields.insert(field.to_string(), profile.get(from).cloned().unwrap_or(Value::Null));
    }
    // the row is made in a transaction of its own that locks the call's row, so two hosts starting at once make one
    // session; the worker's start below holds no lock on the call
    let claimed = moqui_core::service::call::sync_with_owned(
        "org.moqui.agent.PresenterServices.claim#PresenterSession",
        BTreeMap::from([("fields".to_string(), Value::Map(fields.into_iter().collect()))]),
        &moqui_core::service::call::CallOptions {
            disable_authz: true,
            require_new_transaction: Some(true),
            ..moqui_core::service::call::CallOptions::default()
        },
    )?;
    let session_id = claimed
        .get("presenterSessionId")
        .map(to_plain_string)
        .unwrap_or_default();
    if session_id.is_empty() {
        return refuse("exists", "This call already has a presenter");
    }
    let key = moqui_core::user::make_presenter_key(&text(&profile, "runAsUserId"), &format!("content:{session_id}"))?;
    let settings = Settings::read();
    let home = Some(text(&profile, "startPath"))
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| "/qapps".into());
    let start = json!({
        "type": "start",
        "session": session_id,
        "size": size.to_json(),
        "origins": [super::server_origin()],
        "external": false,
        "allow": settings.external_allow,
        "block": settings.external_block,
        "certPins": super::server_pins(&factory),
        "signIn": { "path": "/presenter/signin", "key": key },
        "home": home,
        "actPreviewMs": settings.act_preview_ms,
        "redactKeys": moqui_llm::facade(&factory).conf().content_log.redact_keys,
    });
    let worker_id = worker.worker_id.clone();
    let reply = presenter.request(&worker_id, start, START_WAIT);
    let started = match &reply {
        Ok(reply) => reply.get("ok").and_then(Json::as_bool) == Some(true),
        Err(_) => false,
    };
    if !started {
        let why = match &reply {
            Ok(reply) => reply
                .get("message")
                .and_then(Json::as_str)
                .unwrap_or("refused")
                .to_string(),
            Err(err) => {
                // one that starts after all, once this stopped waiting, is ended by its worker
                if let Some(link) = presenter.links.get(&worker_id) {
                    link.tell(&json!({ "type": "end", "session": session_id, "reason": "startFailed" }));
                }
                err.clone()
            }
        };
        end_row(facade, &session_id, "startFailed")?;
        return refuse("failed", &format!("The presenter's browser did not start: {why}"));
    }
    let answer = reply.unwrap_or_default();
    // into the call (AP2): the chat user an agent member of the room, its CltBrowser leg, and the call tab once this
    // commits; the session goes live when the call tab sends the content tab and its leg takes the stage
    let chat_user = text(&profile, "chatUserId");
    let failed_into_call = |why: String| -> Out {
        end_row(facade, &session_id, "callFailed")?;
        if let Some(session) = one(facade, SESSION, "presenterSessionId", &session_id)? {
            end_on_worker(&session);
        }
        refuse("failed", &why)
    };
    if let Err(why) = super::call::ensure_member(facade, &text(&call, "chatRoomId"), &chat_user) {
        return failed_into_call(format!("The presenter could not join the call's room: {why}"));
    }
    let leg = match super::call::join_leg(&call_id, &chat_user) {
        Ok(leg) => leg,
        Err(err) => return failed_into_call(format!("The presenter could not join the call: {err}")),
    };
    let call_key = moqui_core::user::make_presenter_key(&chat_user, &format!("call:{session_id}"))?;
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut row = one(facade, SESSION, "presenterSessionId", &session_id)?.ok_or_else(|| LibError::new("gone"))?;
    row.set("callLegId", Value::string(&leg));
    row.set(
        "currentUrl",
        Value::string(answer.get("url").and_then(Json::as_str).unwrap_or_default()),
    );
    row.set(
        "currentTitle",
        Value::string(answer.get("title").and_then(Json::as_str).unwrap_or_default()),
    );
    row.update(facade)?;
    super::call::notify(facade, &row);
    super::call::on_air_after_commit(facade, &factory, &session_id, call_key);
    Ok(BTreeMap::from([
        ("presenterSessionId".to_string(), Value::string(session_id)),
        ("statusId".to_string(), Value::string("AgpnStarting")),
    ]))
}

/// How many presenter sessions of the call are not ended.
fn live_session_count(facade: &EntityFacade, call_id: &str) -> Result<i64, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    facade
        .find(SESSION)?
        .eq("callSessionId", Value::string(call_id))
        .condition(moqui_core::entity::Condition::not_equals(
            "statusId",
            Value::string("AgpnEnded"),
        ))
        .use_cache(false)
        .count()
}

/// `claim#PresenterSession` (internal, in a transaction of its own): with the call's row locked, the session's row
/// is made from `fields` when the call has no presenter not ended. Out: `presenterSessionId`, empty when it had one.
fn claim_presenter_session(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(Value::Map(fields)) = parameters.get("fields") else {
        return Err(LibError::new("claim#PresenterSession needs fields"));
    };
    let call_id = fields.get("callSessionId").map(to_plain_string).unwrap_or_default();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let call = facade
        .find("moqui.call.CallSession")?
        .eq("callSessionId", Value::string(&call_id))
        .for_update(true)
        .use_cache(false)
        .one()?;
    if call.is_none() || live_session_count(facade, &call_id)? > 0 {
        return Ok(BTreeMap::new());
    }
    let mut row = facade.make_value(SESSION)?;
    row.set_sequenced_id_primary(facade)?;
    for (field, value) in fields {
        row.set(field, value.clone());
    }
    row.set("startDate", now());
    row.set("lastHostDate", now());
    row.create(facade)?;
    Ok(BTreeMap::from([(
        "presenterSessionId".to_string(),
        Value::string(text(&row, "presenterSessionId")),
    )]))
}

/// Mark the session ended with `reason` (its running request cancelled, its queue dropped), when it is not already.
pub(crate) fn end_row(facade: &EntityFacade, session_id: &str, reason: &str) -> Result<bool, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let Some(mut row) = one(facade, SESSION, "presenterSessionId", session_id)? else {
        return Ok(false);
    };
    if text(&row, "statusId") == "AgpnEnded" {
        return Ok(false);
    }
    row.set("statusId", Value::string("AgpnEnded"));
    row.set("endDate", now());
    row.set("endReason", Value::string(reason));
    row.update(facade)?;
    for request in open_requests(facade, session_id)? {
        settle_request(facade, &request, "AgpqCancelled", None)?;
    }
    // its call tab leaves the call, and every leg hears it ended (the leg gone by itself ends it too: legLeft)
    super::call::notify(facade, &row);
    if !matches!(reason, "legLeft" | "removed" | "merged") {
        super::call::leave(&text(&row, "callLegId"), reason);
    }
    // the content tab's and the call tab's web sessions end with it (§2.3), each its own user's
    let profile = one(facade, "moqui.agent.AgentDefinition", "agentId", &text(&row, "agentId"))?;
    for (visit_field, user_field) in [("contentVisitId", "runAsUserId"), ("callVisitId", "chatUserId")] {
        let visit = text(&row, visit_field);
        let user = profile
            .as_ref()
            .map(|profile| text(profile, user_field))
            .unwrap_or_default();
        if visit.is_empty() || user.is_empty() {
            continue;
        }
        if let Err(err) = moqui_core::user::end_user_sessions(&user, Some(&[visit])) {
            tracing::error!("Assist presenter {session_id}: its {visit_field} web session was not ended: {err}");
        }
    }
    Ok(true)
}

/// The requests of a session that are queued or running, oldest first.
fn open_requests(facade: &EntityFacade, session_id: &str) -> Result<Vec<EntityValue>, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    Ok(facade
        .find(REQUEST)?
        .eq("presenterSessionId", Value::string(session_id))
        .condition(moqui_core::entity::Condition::is_in(
            "statusId",
            vec![Value::string("AgpqQueued"), Value::string("AgpqRunning")],
        ))
        .order_by("requestDate", false)
        .use_cache(false)
        .list()?
        .values()
        .to_vec())
}

/// End a request with `status`; a running one's run is cancelled: the run as the request names it once this is
/// written, so a run tied since the request was read is cancelled too (a tie after this changes nothing, and its
/// starter cancels that run).
pub(crate) fn settle_request(
    facade: &EntityFacade,
    request: &EntityValue,
    status: &str,
    outcome: Option<&str>,
) -> Result<(), LibError> {
    let mut row = request.clone();
    row.set("statusId", Value::string(status));
    row.set("endDate", now());
    if let Some(outcome) = outcome {
        row.set("outcome", Value::string(moqui_llm::tools::format::cut(outcome, 250)));
    }
    row.update(facade)?;
    if text(request, "statusId") == "AgpqRunning" && status == "AgpqCancelled" {
        let run_id = one(
            facade,
            REQUEST,
            "presenterRequestId",
            &text(request, "presenterRequestId"),
        )?
        .map(|now| text(&now, "agentRunId"))
        .unwrap_or_default();
        if !run_id.is_empty() && !run_id.starts_with(super::control::KEY_PREFIX) {
            if let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) {
                if let Err(err) = moqui_llm::run::cancel_run(&factory, &run_id, None) {
                    tracing::debug!("Assist presenter: run {run_id} was not cancelled: {err}");
                }
            }
        }
    }
    Ok(())
}

/// The minute check's part (`super::call`): a request of the session still Running whose run is gone, or ended more
/// than `ENDED_UNSEEN_MILLIS` ago (a node that stopped, a settle that failed; one that ended just now is the
/// observer's, with its outcome and usage), is settled, so it does not hold the queue until the session ends. A claim
/// with no run yet is left for `STUCK_CLAIM_MINUTES`; an MCP client's hold is the lease's ([`super::control`]).
pub(crate) fn settle_orphaned(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    session_id: &str,
) -> Result<(), LibError> {
    let running: Vec<EntityValue> = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade
            .find(REQUEST)?
            .eq("presenterSessionId", Value::string(session_id))
            .eq("statusId", Value::string("AgpqRunning"))
            .use_cache(false)
            .list()?
            .values()
            .to_vec()
    };
    let mut settled = false;
    for request in running {
        let run_id = text(&request, "agentRunId");
        if run_id.starts_with(super::control::KEY_PREFIX) {
            continue;
        }
        let status = if run_id.is_empty() {
            let started = request
                .get("startDate")
                .filter(|value| !value.is_null())
                .and_then(moqui_core::user::value_millis);
            let stuck = started.is_some_and(|at| moqui_core::user::now_millis() - at >= STUCK_CLAIM_MINUTES * 60_000);
            stuck.then_some("AgpqFailed")
        } else {
            let run = one(facade, "moqui.agent.AgentRun", "agentRunId", &run_id)?;
            match run {
                None => Some("AgpqFailed"),
                Some(run) => {
                    let state = moqui_llm::run::RunState::from_status_id(&text(&run, "statusId"));
                    // one that ended just now is the observer's to settle, with its outcome and its usage
                    let ended_since = run
                        .get("endedDate")
                        .filter(|value| !value.is_null())
                        .and_then(moqui_core::user::value_millis)
                        .map(|at| moqui_core::user::now_millis() - at);
                    let unseen = ended_since.is_none_or(|millis| millis >= ENDED_UNSEEN_MILLIS);
                    match state {
                        Some(state) if state.is_terminal() && unseen => {
                            Some(if state == moqui_llm::run::RunState::Completed {
                                "AgpqDone"
                            } else {
                                "AgpqFailed"
                            })
                        }
                        _ => None,
                    }
                }
            }
        };
        if let Some(status) = status {
            let request_id = text(&request, "presenterRequestId");
            settled |= running_update(
                facade,
                &request_id,
                &[
                    ("statusId", Value::string(status)),
                    ("endDate", now()),
                    ("outcome", Value::string("its run ended unseen")),
                ],
            )?;
        }
    }
    if settled {
        start_next(factory, facade, session_id);
    }
    Ok(())
}

/// How long a claimed request may wait for its run to be made before the minute check fails it.
const STUCK_CLAIM_MINUTES: i64 = 2;

/// How long after its run ended a request still Running is taken as unseen by the observer.
const ENDED_UNSEEN_MILLIS: i64 = 60_000;

/// End the requests of `user_id` that wait or run and that they may not go on with ([`super::direct::may_go_on`]), and
/// let the queue move on when one was running.
pub(crate) fn end_requests_of(facade: &EntityFacade, session: &EntityValue, user_id: &str) -> Result<(), LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let session_id = text(session, "presenterSessionId");
    let mut ran = false;
    for request in open_requests(facade, &session_id)? {
        if text(&request, "requestedByUserId") != user_id || super::direct::may_go_on(facade, session, &request)? {
            continue;
        }
        let running = text(&request, "statusId") == "AgpqRunning";
        ran |= running;
        let status = if running { "AgpqCancelled" } else { "AgpqDropped" };
        settle_request(facade, &request, status, Some(super::direct::NO_DIRECTOR))?;
    }
    if ran {
        if let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) {
            start_next(&factory, facade, &session_id);
        }
    }
    Ok(())
}

/// Cancel the session's running request, if one runs.
pub(crate) fn cancel_running(facade: &EntityFacade, session_id: &str) -> Result<(), LibError> {
    for request in open_requests(facade, session_id)? {
        if text(&request, "statusId") == "AgpqRunning" {
            settle_request(facade, &request, "AgpqCancelled", None)?;
        }
    }
    Ok(())
}

/// The panel's data (`get#PresenterPanel`): the requests not ended, oldest first, with the asks (`queue`), the
/// directors and the act log. Never in the notice, which every leg of the call gets, guests too.
pub(crate) fn panel_of(facade: &EntityFacade, session_id: &str) -> Json {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let rows = facade
        .find(REQUEST)
        .and_then(|find| {
            find.eq("presenterSessionId", Value::string(session_id))
                .condition(moqui_core::entity::Condition::is_in(
                    "statusId",
                    vec![
                        Value::string("AgpqAsked"),
                        Value::string("AgpqQueued"),
                        Value::string("AgpqRunning"),
                    ],
                ))
                .order_by("requestDate", false)
                .use_cache(false)
                .list()
        })
        .map(|rows| rows.values().to_vec())
        .unwrap_or_default();
    let queue: Vec<Json> = rows
        .iter()
        .map(|row| {
            let status = match text(row, "statusId").as_str() {
                "AgpqRunning" => "running",
                "AgpqAsked" => "asked",
                _ => "queued",
            };
            let by = text(row, "requestedByUserId");
            let name = one(facade, "moqui.security.UserAccount", "userId", &by)
                .ok()
                .flatten()
                .map(|user| {
                    Some(text(&user, "userFullName"))
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| text(&user, "username"))
                })
                .unwrap_or_else(|| by.clone());
            json!({ "presenterRequestId": text(row, "presenterRequestId"), "requestedBy": by, "requestedByName": name,
                "text": moqui_llm::tools::format::cut(&text(row, "requestText"), 200), "status": status })
        })
        .collect();
    json!({
        "queue": queue,
        "directors": super::direct::directors(facade, session_id),
        "acts": super::direct::acts(facade, session_id),
    })
}

/// `get#PresenterPanel`: the panel's data, for the call's hosts, the session's directors and an AgentAdmin.
fn get_presenter_panel(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let id = param(parameters, "presenterSessionId");
    let Some(session) = one(facade, SESSION, "presenterSessionId", &id)? else {
        return refuse("notFound", "Presenter not found");
    };
    let user = me();
    if !controls(facade, &session, &user)? && !super::direct::may_direct(facade, &session, &user)? {
        return refuse("notFound", "Presenter not found");
    }
    let panel = panel_of(facade, &id);
    Ok(["queue", "directors", "acts"]
        .into_iter()
        .map(|field| (field.to_string(), moqui_lib::json::from_json(&panel[field])))
        .collect())
}

/// Tell the worker to end the session, from the node of its browser: another node asks that one ([`super::route`];
/// failure tolerant: the worker ends it anyway when the link drops, and the owner's minute check closes it).
pub(crate) fn end_on_worker(session: &EntityValue) {
    let Some(presenter) = presenter() else {
        return;
    };
    if let Some(factory) = presenter.factory() {
        if !super::route::is_owner(&factory, session) {
            if let Some(facade) = factory.entity() {
                super::route::ask_owner(&facade, session, "end", None);
            }
            return;
        }
    }
    let message = json!({ "type": "end", "session": text(session, "presenterSessionId"), "reason": "ended" });
    if let Err(err) = presenter.request(&text(session, "workerId"), message, std::time::Duration::from_secs(10)) {
        tracing::debug!(
            "Assist presenter: the worker's end of {}: {err}",
            text(session, "presenterSessionId")
        );
    }
}

/// `end#PresenterSession`.
fn end_presenter_session(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let id = param(parameters, "presenterSessionId");
    let Some(session) = one(facade, SESSION, "presenterSessionId", &id)? else {
        return refuse("notFound", "Presenter not found");
    };
    if !controls(facade, &session, &me())? {
        return refuse("notFound", "Presenter not found");
    }
    let reason = Some(param(parameters, "reason"))
        .filter(|reason| !reason.is_empty())
        .unwrap_or("ended".into());
    if end_row(facade, &id, &reason)? {
        end_on_worker(&session);
    }
    Ok(BTreeMap::new())
}

/// `endAll#PresenterSessions` (AgentAdmin, System › LLM › Presenters).
fn end_all_presenter_sessions(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !moqui_core::user::has_permission("AgentAdmin").unwrap_or(false) {
        return refuse("notAllowed", "Ending every presenter needs AgentAdmin");
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let live = facade
        .find(SESSION)?
        .condition(moqui_core::entity::Condition::not_equals(
            "statusId",
            Value::string("AgpnEnded"),
        ))
        .use_cache(false)
        .list()?;
    let mut ended = 0_i64;
    for session in live.values() {
        if end_row(facade, &text(session, "presenterSessionId"), "endAll")? {
            end_on_worker(session);
            ended += 1;
        }
    }
    Ok(BTreeMap::from([("ended".to_string(), Value::I64(ended))]))
}

fn set_status(parameters: &Parameters, facade: &EntityFacade, from: &str, to: &str, reason: &str) -> Out {
    let id = param(parameters, "presenterSessionId");
    let Some(mut session) = one(facade, SESSION, "presenterSessionId", &id)? else {
        return refuse("notFound", "Presenter not found");
    };
    // any director pauses (§2.11); a host resumes
    let user = me();
    let allowed = controls(facade, &session, &user)?
        || (to == "AgpnPaused" && super::direct::may_direct(facade, &session, &user)?);
    if !allowed {
        return refuse("notFound", "Presenter not found");
    }
    if text(&session, "statusId") != from {
        return Ok(BTreeMap::from([(
            "statusId".to_string(),
            Value::string(text(&session, "statusId")),
        )]));
    }
    session.set("statusId", Value::string(to));
    session.set(
        "pauseReason",
        if to == "AgpnPaused" {
            Value::string(reason)
        } else {
            Value::Null
        },
    );
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        session.update(facade)?;
    }
    if to == "AgpnPaused" {
        // Pause stops acting at once: the running request is cancelled (§2.11)
        cancel_running(facade, &id)?;
    } else {
        // back on the stage when it is free (a host's Stop presentation, another presenter who stopped since)
        if !super::call::present(&text(&session, "callLegId")) && !text(&session, "callLegId").is_empty() {
            session.set("statusId", Value::string("AgpnPaused"));
            session.set("pauseReason", Value::string("stageTaken"));
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            session.update(facade)?;
            super::call::notify(facade, &session);
            return refuse("stageTaken", "Someone else is presenting; resume when they stop");
        }
        if let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) {
            start_next(&factory, facade, &id);
        }
    }
    super::call::notify(facade, &session);
    Ok(BTreeMap::from([("statusId".to_string(), Value::string(to))]))
}

/// `pause#PresenterSession`: by a host or a director, with the reason `paused` (the automatic pauses set their own).
fn pause_presenter_session(parameters: &Parameters, facade: &EntityFacade) -> Out {
    set_status(parameters, facade, "AgpnLive", "AgpnPaused", "paused")
}

/// `resume#PresenterSession`.
fn resume_presenter_session(parameters: &Parameters, facade: &EntityFacade) -> Out {
    set_status(parameters, facade, "AgpnPaused", "AgpnLive", "")
}

/// `update#PresenterSession`: a host changes the content tab's size (the agent's permission does not gate it), whether
/// guests may watch, and whether the agent may change the size; each given parameter is changed, the rest kept.
fn update_presenter_session(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let id = param(parameters, "presenterSessionId");
    let Some(mut session) = one(facade, SESSION, "presenterSessionId", &id)? else {
        return refuse("notFound", "Presenter not found");
    };
    if !controls(facade, &session, &me())? {
        return refuse("notFound", "Presenter not found");
    }
    if text(&session, "statusId") == "AgpnEnded" {
        return refuse("ended", "The presenter has ended");
    }
    let size_text = param(parameters, "size");
    let size = if size_text.is_empty() {
        None
    } else {
        match BrowserSize::parse(&size_text) {
            Some(size) => Some(size),
            None => return refuse("badRequest", &format!("{size_text} is not a size")),
        }
    };
    if let Some(size) = size {
        session.set(
            "size",
            Value::string(format!("{}x{}x{}", size.width, size.height, size.scale)),
        );
    }
    for field in ["guestsView", "agentMayResize"] {
        if !param(parameters, field).is_empty() {
            session.set(field, Value::string(if flag(parameters, field) { "Y" } else { "N" }));
        }
    }
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        session.update(facade)?;
    }
    if size.is_some() {
        apply_size(facade, &session);
    }
    // the notice carries guestsView, which the media node's guest gate follows
    super::call::notify(facade, &session);
    Ok(BTreeMap::from([
        ("statusId".to_string(), Value::string(text(&session, "statusId"))),
        ("size".to_string(), Value::string(text(&session, "size"))),
    ]))
}

/// The content tab takes the session's stored size, at the node of its browser (failure tolerant: logged).
pub(crate) fn apply_size(facade: &EntityFacade, session: &EntityValue) {
    let Some(presenter) = presenter() else {
        return;
    };
    let Some(factory) = presenter.factory() else {
        return;
    };
    if !super::route::is_owner(&factory, session) {
        super::route::ask_owner(facade, session, "size", None);
        return;
    }
    let Some(size) = BrowserSize::parse(&text(session, "size")) else {
        return;
    };
    let message = json!({ "type": "command", "session": text(session, "presenterSessionId"),
        "command": moqui_llm::browser::BrowserCommand::Size { size }.to_json() });
    let worker = text(session, "workerId");
    let session_id = text(session, "presenterSessionId");
    // after the caller's commit is not needed: the worker keeps no row; off this thread, as a command may take a while
    std::thread::spawn(move || {
        if let Err(err) = presenter.request(&worker, message, super::COMMAND_WAIT) {
            tracing::warn!("Assist presenter {session_id}: the content tab did not take its new size: {err}");
        }
    });
}

/// `raise#PresenterCap`: a host raises the session's cap once, each part up to the profile's maximum (the maximum when
/// not given); a session paused at its cap goes on when the new cap is above what it used.
fn raise_presenter_cap(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let id = param(parameters, "presenterSessionId");
    let Some(mut session) = one(facade, SESSION, "presenterSessionId", &id)? else {
        return refuse("notFound", "Presenter not found");
    };
    if !controls(facade, &session, &me())? {
        return refuse("notFound", "Presenter not found");
    }
    if text(&session, "statusId") == "AgpnEnded" {
        return refuse("ended", "The presenter has ended");
    }
    if text(&session, "capRaised") == "Y" {
        return refuse("raised", "The presenter's limit was raised once already for this call");
    }
    let profile = one(
        facade,
        "moqui.agent.AgentDefinition",
        "agentId",
        &text(&session, "agentId"),
    )?;
    let max = |field: &str| profile.as_ref().map(|p| text(p, field)).unwrap_or_default();
    let (max_tokens, max_cost) = (max("sessionCapMaxTokens"), max("sessionCapMaxCost"));
    if max_tokens.is_empty() && max_cost.is_empty() {
        return refuse("noMax", "This presenter profile's limit cannot be raised");
    }
    let (tokens, cost) = match (
        raised_part::<i64>(&param(parameters, "capTokens"), &max_tokens, "capTokens"),
        raised_part::<f64>(&param(parameters, "capCost"), &max_cost, "capCost"),
    ) {
        (Ok(tokens), Ok(cost)) => (tokens, cost),
        (Err(why), _) | (_, Err(why)) => return refuse("badRequest", &why),
    };
    if let Some(tokens) = tokens {
        session.set("capTokens", Value::I64(tokens));
    }
    if let Some(cost) = cost {
        session.set("capCost", Value::string(format!("{cost:.4}")));
    }
    session.set("capRaised", Value::string("Y"));
    let goes_on = text(&session, "statusId") == "AgpnPaused"
        && text(&session, "pauseReason") == "sessionCap"
        && !over_cap(&session);
    if goes_on {
        session.set("statusId", Value::string("AgpnLive"));
        session.set("pauseReason", Value::Null);
    }
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        session.update(facade)?;
    }
    if goes_on {
        start_next(&factory()?, facade, &id);
    }
    super::call::notify(facade, &session);
    Ok(BTreeMap::from([(
        "statusId".to_string(),
        Value::string(text(&session, "statusId")),
    )]))
}

/// A part of a raised cap: `given`, else the profile's maximum `max`, never over it; none when the profile has no
/// maximum for it.
pub(crate) fn raised_part<T>(given: &str, max: &str, name: &str) -> Result<Option<T>, String>
where
    T: std::str::FromStr + PartialOrd + Copy + Default,
{
    if max.is_empty() {
        return Ok(None);
    }
    let max_value: T = max
        .parse()
        .map_err(|_| format!("the profile's {name} maximum is not a number"))?;
    let value: T = if given.is_empty() {
        max_value
    } else {
        given.parse().map_err(|_| format!("{name} is not a number"))?
    };
    if value > max_value {
        return Err(format!("{name} is over the profile's maximum, {max}"));
    }
    // a cap of nothing is no cap (over_cap)
    if value <= T::default() {
        return Err(format!("{name} is more than nothing"));
    }
    Ok(Some(value))
}

/// `request#Presenter`: a request of a host or a director to a live session, queued; the queue moves once the call
/// commits. Its `statusId` out is the status at queueing (AgpqQueued), not whether it has started.
fn request_presenter(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let id = param(parameters, "presenterSessionId");
    let request_text = param(parameters, "requestText");
    if request_text.is_empty() {
        return refuse("badRequest", "Say what the presenter should do");
    }
    let user = me();
    let Some(session) = one(facade, SESSION, "presenterSessionId", &id)? else {
        return refuse("notFound", "Presenter not found");
    };
    let Some(call) = one(
        facade,
        "moqui.call.CallSession",
        "callSessionId",
        &text(&session, "callSessionId"),
    )?
    else {
        return refuse("notFound", "Presenter not found");
    };
    if text(&call, "statusId") == "CssEnded" || !super::direct::may_direct(facade, &session, &user)? {
        return refuse("notFound", "Presenter not found");
    }
    if text(&session, "statusId") == "AgpnEnded" {
        return refuse("ended", "The presenter has ended");
    }
    let request_id = super::direct::add_request(facade, &id, &user, &request_text, None, "AgpqQueued")?;
    let factory = factory()?;
    start_next(&factory, facade, &id);
    if let Some(session) = one(facade, SESSION, "presenterSessionId", &id)? {
        super::call::notify(facade, &session);
    }
    let status = one(facade, REQUEST, "presenterRequestId", &request_id)?
        .map(|row| text(&row, "statusId"))
        .unwrap_or_default();
    Ok(BTreeMap::from([
        ("presenterRequestId".to_string(), Value::string(request_id)),
        ("statusId".to_string(), Value::string(status)),
    ]))
}

/// The queue of a session moves on, at the node of its browser ([`super::route`]), once the caller's transaction
/// commits: the claim locks the session's row in a transaction of its own, which would wait on a caller that holds it
/// (or a key share on it, an insert of a request), and would not see the caller's requests before they commit.
pub(crate) fn start_next(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, session_id: &str) {
    match facade.transactions_for(SESSION) {
        Ok(tx) if tx.in_transaction() => {
            let factory_after = Arc::clone(factory);
            let session = session_id.to_string();
            let moved = tx.on_commit(move || {
                let moved = in_context(&factory_after, |facade| {
                    super::route::next(&factory_after, facade, &session);
                    Ok(())
                });
                if let Err(err) = moved {
                    tracing::error!("Assist presenter {session}: the queue could not move on: {err}");
                }
            });
            if let Err(err) = moved {
                tracing::error!("Assist presenter {session_id}: the queue will not move on: {err}");
            }
        }
        _ => super::route::next(factory, facade, session_id),
    }
}

/// How a claimed request's run starts in a test: a stand-in for the presenter's run, answering its run id and state.
#[cfg(test)]
pub(crate) type Starter = fn(
    &Arc<ExecutionContextFactory>,
    &moqui_llm::presenter::PresenterRun,
) -> Result<(String, moqui_llm::run::RunState), String>;

/// A request's run, made and not yet submitted: its id, its state as made (a run refused at its start, as over a
/// quota, is already ended), and what [`moqui_llm::presenter::submit`] takes (none for a test's stand-in).
struct MadeRun {
    run_id: String,
    state: moqui_llm::run::RunState,
    started: Option<moqui_llm::run::Started>,
}

fn start_run(
    factory: &Arc<ExecutionContextFactory>,
    run: &moqui_llm::presenter::PresenterRun,
) -> Result<MadeRun, String> {
    #[cfg(test)]
    if let Some(start) = TEST_START.with(std::cell::Cell::get) {
        return start(factory, run).map(|(run_id, state)| MadeRun {
            run_id,
            state,
            started: None,
        });
    }
    moqui_llm::presenter::start(factory, run)
        .map(|started| MadeRun {
            run_id: started.run_id.clone(),
            state: started.state,
            started: Some(started),
        })
        .map_err(|err| err.to_string())
}

/// Submit a run tied to its request.
fn submit_run(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, made: &MadeRun) -> Result<(), String> {
    #[cfg(test)]
    if made.started.is_none() {
        // a stand-in's submit: what its request names as its run at that moment, for the test to read
        let tied = one(facade, REQUEST, "agentRunId", &made.run_id)
            .ok()
            .flatten()
            .map(|request| text(&request, "presenterRequestId"));
        TEST_SUBMITTED.with(|submitted| submitted.borrow_mut().push((made.run_id.clone(), tied)));
        return Ok(());
    }
    // the facade is the stand-in's only
    let _ = facade;
    match &made.started {
        Some(started) => moqui_llm::presenter::submit(factory, started).map_err(|err| err.to_string()),
        None => Ok(()),
    }
}

/// Cancel a request's run that will not go on (failure tolerant: logged).
fn cancel_run_of(factory: &Arc<ExecutionContextFactory>, session_id: &str, run_id: &str) {
    if let Err(err) = moqui_llm::run::cancel_run(factory, run_id, None) {
        tracing::warn!("Assist presenter {session_id}: run {run_id} was not cancelled: {err}");
    }
}

#[cfg(test)]
thread_local! {
    /// A test's stand-in for a request's run, on its thread.
    pub(crate) static TEST_START: std::cell::Cell<Option<Starter>> = const { std::cell::Cell::new(None) };
    /// The stand-in runs submitted, each with the request that named it as its run then.
    pub(crate) static TEST_SUBMITTED: std::cell::RefCell<Vec<(String, Option<String>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Start the first queued request of a live session when none runs, on this node, its owner (failure tolerant: a
/// request that cannot start fails and the next is tried). The request is claimed Running with the session's row
/// locked, as an MCP client's hold is taken ([`super::control::take_hold`]), so the two never both run; its run is made
/// after that commits, tied to the request only while it is still Running (a host's cancel meanwhile cancels the run),
/// and only then submitted, so the run's end always finds its request. Whatever fails after the claim fails the request,
/// unless it was settled meanwhile, and cancels a run made for it.
pub(crate) fn start_next_here(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, session_id: &str) {
    loop {
        let claimed = match claim_next(facade, session_id) {
            Ok(Some(claimed)) => claimed,
            Ok(None) => return,
            Err(err) => {
                tracing::error!("Assist presenter {session_id}: the queue could not move on: {err}");
                return;
            }
        };
        let (session, next) = claimed;
        let request_id = text(&next, "presenterRequestId");
        let started = (|| -> Result<MadeRun, String> {
            let call = one(
                facade,
                "moqui.call.CallSession",
                "callSessionId",
                &text(&session, "callSessionId"),
            )
            .map_err(|err| err.to_string())?;
            let room_id = call.as_ref().map(|call| text(call, "chatRoomId")).unwrap_or_default();
            let run = moqui_llm::presenter::PresenterRun {
                request_id: request_id.clone(),
                requester: text(&next, "requestedByUserId"),
                agent_id: text(&session, "agentId"),
                room_id,
                thread_root: text(&next, "threadRootEventSeq").parse().ok(),
                text: text(&next, "requestText"),
                url: text(&session, "currentUrl"),
                title: text(&session, "currentTitle"),
                size: text(&session, "size"),
                earlier: earlier_outcomes(facade, session_id).map_err(|err| err.to_string())?,
            };
            start_run(factory, &run)
        })();
        let tied = started.and_then(|made| {
            let tied = match running_update(facade, &request_id, &[("agentRunId", Value::string(&made.run_id))]) {
                Ok(tied) => tied,
                Err(err) => {
                    cancel_run_of(factory, session_id, &made.run_id);
                    return Err(err.to_string());
                }
            };
            if !tied {
                // settled while it started (a host's cancel): its run does not go on
                cancel_run_of(factory, session_id, &made.run_id);
                return Ok(());
            }
            if made.state.is_terminal() {
                // refused as it was made (a quota): the request fails now, not when no end ever comes
                return Err(format!("its run ended as it was made ({})", made.state.status_id()));
            }
            if let Err(err) = submit_run(factory, facade, &made) {
                cancel_run_of(factory, session_id, &made.run_id);
                return Err(err);
            }
            Ok(())
        });
        match tied {
            Ok(()) => return,
            Err(err) => {
                tracing::warn!("Assist presenter {session_id}: request {request_id} did not start: {err}");
                let outcome = cut_outcome(&format!("did not start: {err}"));
                let failed = running_update(
                    facade,
                    &request_id,
                    &[
                        ("statusId", Value::string("AgpqFailed")),
                        ("endDate", now()),
                        ("outcome", Value::string(outcome)),
                    ],
                );
                if let Err(err) = failed {
                    tracing::error!("Assist presenter {session_id}: request {request_id} was not failed: {err}");
                    return;
                }
            }
        }
    }
}

fn cut_outcome(outcome: &str) -> String {
    moqui_llm::tools::format::cut(outcome, 250)
}

/// Set `fields` of the request while it is still Running: whether it was.
fn running_update(facade: &EntityFacade, request_id: &str, fields: &[(&str, Value)]) -> Result<bool, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let changed = facade
        .find(REQUEST)?
        .eq("presenterRequestId", Value::string(request_id))
        .eq("statusId", Value::string("AgpqRunning"))
        .update_all(
            fields
                .iter()
                .map(|(field, value)| ((*field).to_string(), value.clone())),
        )?;
    Ok(changed > 0)
}

/// The session and its first queued request, claimed Running in a transaction of its own with the session's row
/// locked, when the session is live and no request runs. A request whose sender directs the session no more is dropped.
pub(crate) fn claim_next(
    facade: &EntityFacade,
    session_id: &str,
) -> Result<Option<(EntityValue, EntityValue)>, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    facade
        .transactions_for(SESSION)?
        .run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
            let Some(mut session) = facade
                .find(SESSION)?
                .eq("presenterSessionId", Value::string(session_id))
                .for_update(true)
                .use_cache(false)
                .one()?
            else {
                return Ok(None);
            };
            if text(&session, "statusId") != "AgpnLive" {
                return Ok(None);
            }
            let open = open_requests(facade, session_id)?;
            if open.iter().any(|request| text(request, "statusId") == "AgpqRunning") {
                return Ok(None);
            }
            let mut next = None;
            for request in open {
                if super::direct::may_go_on(facade, &session, &request)? {
                    next = Some(request);
                    break;
                }
                settle_request(facade, &request, "AgpqDropped", Some(super::direct::NO_DIRECTOR))?;
            }
            let Some(mut next) = next else {
                return Ok(None);
            };
            next.set("statusId", Value::string("AgpqRunning"));
            next.set("startDate", now());
            next.update(facade)?;
            session.set("lastRequestDate", now());
            session.update(facade)?;
            Ok(Some((session, next)))
        })
}

fn earlier_outcomes(facade: &EntityFacade, session_id: &str) -> Result<Vec<String>, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let done = facade
        .find(REQUEST)?
        .eq("presenterSessionId", Value::string(session_id))
        .eq("statusId", Value::string("AgpqDone"))
        .order_by("endDate", true)
        .limit(EARLIER)
        .use_cache(false)
        .list()?;
    let mut lines: Vec<String> = done
        .values()
        .iter()
        .map(|row| {
            format!(
                "{} → {}",
                moqui_llm::tools::format::cut(&text(row, "requestText"), 80),
                text(row, "outcome")
            )
        })
        .collect();
    lines.reverse();
    Ok(lines)
}

/// `get#PresenterProfiles`: the profiles the caller may pick for the call.
fn get_presenter_profiles(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    let user = me();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let rows = facade.find("moqui.agent.AgentDefinition")?.use_cache(false).list()?;
    let profiles: Vec<Json> = rows
        .values()
        .iter()
        .filter(|row| presenter_profile(row) && may_use(row, &user))
        .map(|row| {
            json!({"agentId": text(row, "agentId"), "agentName": text(row, "agentName"),
            "description": text(row, "description")})
        })
        .collect();
    Ok(BTreeMap::from([(
        "profiles".to_string(),
        moqui_lib::json::from_json(&Json::Array(profiles)),
    )]))
}

/// `get#PresenterSessions` (AgentAdmin): the live sessions of every node.
fn get_presenter_sessions(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !moqui_core::user::has_permission("AgentAdmin").unwrap_or(false) {
        return refuse("notAllowed", "The presenter list needs AgentAdmin");
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let rows = facade
        .find(SESSION)?
        .condition(moqui_core::entity::Condition::not_equals(
            "statusId",
            Value::string("AgpnEnded"),
        ))
        .order_by("startDate", true)
        .use_cache(false)
        .list()?;
    let fields = [
        "presenterSessionId",
        "callSessionId",
        "agentId",
        "startedByUserId",
        "workerId",
        "ownerInstanceId",
        "statusId",
        "pauseReason",
        "size",
        "currentUrl",
        "currentTitle",
        "startDate",
    ];
    let sessions: Vec<Json> = rows
        .values()
        .iter()
        .map(|row| {
            Json::Object(
                fields
                    .iter()
                    .map(|field| ((*field).to_string(), json!(text(row, field))))
                    .collect(),
            )
        })
        .collect();
    Ok(BTreeMap::from([(
        "sessions".to_string(),
        moqui_lib::json::from_json(&Json::Array(sessions)),
    )]))
}

/// The readiness provider of the presenter's browser workers.
const READINESS: &str = "agent.presenterWorkers";

/// Whether one of `worker_urls` (comma separated) is a worker on another machine: its `ws://` link carries the bearer
/// token and the one-time sign-in keys in the clear.
pub(crate) fn plain_remote_link(worker_urls: &str) -> bool {
    worker_urls
        .split(',')
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .any(|url| {
            let host = url
                .trim_start_matches("ws://")
                .split(['/', '?'])
                .next()
                .unwrap_or("")
                .rsplit_once(':')
                .map_or_else(|| url.trim_start_matches("ws://"), |(host, _)| host)
                .trim_matches(['[', ']']);
            !(host == "localhost" || host == "::1" || host.starts_with("127."))
        })
}

/// The readiness of the presenter's browsers: its state (`ready` or `warning`), reason code and message. `child` is a
/// child worker of this server (no `worker-urls`), `plain_remote` a worker on another machine over `ws://`, `blocked`
/// why no worker may take a session when none may.
pub(crate) fn readiness_of(
    enabled: bool,
    child: bool,
    plain_remote: bool,
    production: bool,
    blocked: Option<&str>,
) -> (&'static str, Option<&'static str>, String) {
    if !enabled {
        return ("ready", None, "The Assist presenter is off".to_string());
    }
    if child && production {
        return (
            "warning",
            Some("CHILD_WORKER"),
            "The presenter's browser worker runs as a child of this server, as its user, with its files, conf and \
             database credentials in reach: run it under a user of its own or in a container (calls/presenter@worker-urls)"
                .to_string(),
        );
    }
    if plain_remote && production {
        return (
            "warning",
            Some("PLAIN_LINK"),
            "A browser worker on another machine is dialed over ws://, which carries its token and the presenter's \
             one-time sign-in keys in the clear: keep the link on a private network only this server and the worker \
             reach (wss:// is after the first release)"
                .to_string(),
        );
    }
    match blocked {
        Some(why) if why != "every browser worker is full" => (
            "warning",
            Some("NO_WORKER"),
            format!("No browser worker can take a presenter: {why}"),
        ),
        _ => (
            "ready",
            None,
            "The presenter's browser workers are connected".to_string(),
        ),
    }
}

/// `check#PresenterReadiness`, the readiness provider `agent.presenterWorkers` (`ADMIN_OVERVIEW_VIEW` or
/// `AgentAdmin`): one check, a warning for a child worker in production or no worker that may take a session.
fn check_presenter_readiness(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    if param(parameters, "providerKey") != READINESS {
        return Err(LibError::new(format!(
            "Unknown presenter readiness check {}",
            param(parameters, "providerKey")
        )));
    }
    let permitted = |name: &str| moqui_core::user::has_permission(name).unwrap_or(false);
    if !permitted("ADMIN_OVERVIEW_VIEW") && !permitted("AgentAdmin") {
        // a refusal of the caller (403), not a fault; Readiness.js reads its reason code
        return Err(moqui_core::context::Error::of_kind(
            moqui_core::context::ErrorKind::Unauthorized,
            "PERMISSION_DENIED: ADMIN_OVERVIEW_VIEW is required",
        )
        .into());
    }
    let blocked = presenter().and_then(|presenter| match presenter.links.roomiest() {
        Some(_) => None,
        None => Some(presenter.links.why_none()),
    });
    let urls = super::setting("worker-urls");
    let (state, reason, message) = readiness_of(
        super::enabled(),
        urls.is_empty(),
        plain_remote_link(&urls),
        moqui_core::context::conf_env::setting("instance@instance-purpose").trim() == "production",
        blocked.as_deref(),
    );
    let mut check = moqui_lib::object::ValueMap::default();
    check.insert("checkKey".to_string(), Value::string(READINESS));
    check.insert("title".to_string(), Value::string("Assist presenter's browsers"));
    check.insert("state".to_string(), Value::string(state));
    check.insert("reasonCode".to_string(), reason.map_or(Value::Null, Value::string));
    check.insert("message".to_string(), Value::string(message));
    check.insert("subject".to_string(), Value::string("Instance"));
    Ok(BTreeMap::from([(
        "checks".to_string(),
        Value::List(vec![Value::Map(check)]),
    )]))
}

/// `signIn#Presenter`: the content tab's (or AP2's call tab's) one-time key, from `/presenter/signin`.
fn sign_in_presenter(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let mark = match moqui_core::user::sign_in_presenter_key(&param(parameters, "key")) {
        Ok(mark) => mark,
        Err(_) => return refuse("refused", "This sign-in is not valid"),
    };
    // each tab's web session is ended with the presenter (end_row)
    let (field, session_id) = match (mark.strip_prefix("content:"), mark.strip_prefix("call:")) {
        (Some(id), _) => ("contentVisitId", Some(id)),
        (_, Some(id)) => ("callVisitId", Some(id)),
        _ => ("", None),
    };
    if let Some(session_id) = session_id {
        let visit = moqui_core::user::visit_id().ok().flatten().unwrap_or_default();
        if let Some(mut row) = one(facade, SESSION, "presenterSessionId", session_id)? {
            row.set(field, Value::string(visit));
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            row.update(facade)?;
        }
    }
    Ok(BTreeMap::new())
}

/// The content tab's size after a `size` command.
pub(crate) fn note_size(facade: &EntityFacade, session_id: &str, size: &str) {
    // the provider runs under a read tool's fence: the size is the presenter's own row
    let _lifted = moqui_core::entity::fence::lift();
    let updated = (|| -> Result<(), LibError> {
        if let Some(mut row) = one(facade, SESSION, "presenterSessionId", session_id)? {
            row.set("size", Value::string(size));
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            row.update(facade)?;
        }
        Ok(())
    })();
    if let Err(err) = updated {
        tracing::error!("Assist presenter {session_id}: its size was not kept: {err}");
    }
}

/// A worker's `event` or `ended`.
pub(crate) fn worker_event(factory: &Arc<ExecutionContextFactory>, worker_id: &str, message: &Json) {
    let session_id = message
        .get("session")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_string();
    let handled = in_context(factory, |facade| {
        let Some(mut row) = one(facade, SESSION, "presenterSessionId", &session_id)? else {
            return Ok(());
        };
        if text(&row, "workerId") != worker_id {
            return Ok(());
        }
        if super::super::browser_worker::protocol::type_of(message) == "ended" {
            let reason = message.get("reason").and_then(Json::as_str).unwrap_or("ended");
            end_row(facade, &session_id, &format!("worker:{reason}"))?;
            return Ok(());
        }
        if message.get("event").and_then(Json::as_str) == Some("nav") {
            row.set(
                "currentUrl",
                Value::string(message.get("url").and_then(Json::as_str).unwrap_or_default()),
            );
            row.set(
                "currentTitle",
                Value::string(message.get("title").and_then(Json::as_str).unwrap_or_default()),
            );
            row.update(facade)?;
            super::call::notify(facade, &row);
        }
        Ok(())
    });
    if let Err(err) = handled {
        tracing::error!("Assist presenter {session_id}: a worker event was not kept: {err}");
    }
}

/// The link to `worker_id` dropped: its sessions owned here end (`workerGone`).
pub(crate) fn worker_gone(factory: &Arc<ExecutionContextFactory>, worker_id: &str) {
    let node = super::own_node(factory);
    let ended = in_context(factory, |facade| {
        let rows = facade
            .find(SESSION)?
            .eq("workerId", Value::string(worker_id))
            .eq("ownerInstanceId", Value::string(&node))
            .condition(moqui_core::entity::Condition::not_equals(
                "statusId",
                Value::string("AgpnEnded"),
            ))
            .use_cache(false)
            .list()?;
        for row in rows.values() {
            end_row(facade, &text(row, "presenterSessionId"), "workerGone")?;
        }
        Ok(())
    });
    if let Err(err) = ended {
        tracing::error!("Assist presenter: the sessions of worker {worker_id} were not ended: {err}");
    }
}

/// The hooks of presenter runs: a request that ends is settled with its outcome, the session's totals and failure
/// count move, and the queue's next request starts.
pub(crate) struct Hooks;

impl moqui_llm::presenter::PresenterHooks for Hooks {
    fn room_request(
        &self,
        factory: &Arc<ExecutionContextFactory>,
        request: &moqui_llm::presenter::RoomRequest,
    ) -> moqui_llm::presenter::Routed {
        super::direct::room_request(factory, request)
    }

    fn resume_elsewhere(&self, factory: &Arc<ExecutionContextFactory>, run_id: &str) -> bool {
        let Some(facade) = factory.entity() else {
            return false;
        };
        let session = one(&facade, REQUEST, "agentRunId", run_id).and_then(|request| match request {
            Some(request) => one(
                &facade,
                SESSION,
                "presenterSessionId",
                &text(&request, "presenterSessionId"),
            ),
            None => Ok(None),
        });
        match session {
            Ok(Some(session)) if !super::route::is_owner(factory, &session) => {
                super::route::ask_owner(&facade, &session, "resume", Some(run_id));
                true
            }
            Ok(_) => false,
            Err(err) => {
                tracing::error!("Assist presenter: the session of run {run_id} could not be read: {err}");
                false
            }
        }
    }

    fn controls(&self, _factory: &Arc<ExecutionContextFactory>) -> bool {
        super::control::available()
    }

    fn control_start(
        &self,
        factory: &Arc<ExecutionContextFactory>,
        start: &moqui_llm::presenter::ControlStart,
    ) -> Result<moqui_llm::presenter::Control, String> {
        super::control::start(factory, start)
    }

    fn control(
        &self,
        factory: &Arc<ExecutionContextFactory>,
        user_id: &str,
        session: Option<&str>,
        take: bool,
    ) -> Result<moqui_llm::presenter::Control, String> {
        super::control::control(factory, user_id, session, take)
    }

    fn control_stop(
        &self,
        factory: &Arc<ExecutionContextFactory>,
        user_id: &str,
        session: Option<&str>,
    ) -> Result<String, String> {
        super::control::stop(factory, user_id, session)
    }

    fn card_sender(&self, facade: &EntityFacade, room_id: &str) -> Option<String> {
        super::control::card_sender(facade, room_id)
    }

    fn observe(&self, factory: &Arc<ExecutionContextFactory>, batch: &RunEvents) {
        if let Some(facade) = factory.entity() {
            super::direct::narrate(factory, &facade, batch);
        }
        let Some(done) = batch
            .events
            .iter()
            .find(|(_, kind, _)| kind == "run.done")
            .map(|(_, _, payload)| payload)
        else {
            return;
        };
        let Some(facade) = factory.entity() else {
            return;
        };
        let settled = (|| -> Result<Option<String>, LibError> {
            let Some(request) = one(&facade, REQUEST, "agentRunId", &batch.run_id)? else {
                return Ok(None);
            };
            if text(&request, "statusId") != "AgpqRunning" {
                return Ok(Some(text(&request, "presenterSessionId")));
            }
            let state = done.get("state").and_then(Json::as_str).unwrap_or_default();
            let answer = done.pointer("/result/text").and_then(Json::as_str).unwrap_or_default();
            let line = answer
                .lines()
                .map(str::trim)
                .rfind(|line| !line.is_empty())
                .unwrap_or(state);
            let status = if state == "completed" { "AgpqDone" } else { "AgpqFailed" };
            settle_request(&facade, &request, status, Some(line))?;
            let session_id = text(&request, "presenterSessionId");
            if let Some(mut session) = one(&facade, SESSION, "presenterSessionId", &session_id)? {
                add_usage(&facade, &mut session, &batch.run_id)?;
                let failed = basic_i64(&session, "failedInRow");
                session.set(
                    "failedInRow",
                    Value::I64(if status == "AgpqDone" { 0 } else { failed + 1 }),
                );
                let limit = i64::try_from(super::setting_number("failure-limit", 3)).unwrap_or(3);
                let over_cap = over_cap(&session);
                if text(&session, "statusId") == "AgpnLive" && (failed + 1 >= limit && status != "AgpqDone" || over_cap)
                {
                    session.set("statusId", Value::string("AgpnPaused"));
                    session.set(
                        "pauseReason",
                        Value::string(if over_cap { "sessionCap" } else { "failures" }),
                    );
                }
                session.update(&facade)?;
            }
            Ok(Some(session_id))
        })();
        match settled {
            Ok(Some(session_id)) => {
                start_next(factory, &facade, &session_id);
                if let Ok(Some(session)) = one(&facade, SESSION, "presenterSessionId", &session_id) {
                    super::call::notify(&facade, &session);
                }
            }
            Ok(None) => {}
            Err(err) => tracing::error!("Assist presenter: run {} was not settled: {err}", batch.run_id),
        }
    }
}

fn basic_i64(row: &EntityValue, field: &str) -> i64 {
    text(row, field).parse().unwrap_or(0)
}

/// Add the run's tokens and cost to the session's totals.
fn add_usage(facade: &EntityFacade, session: &mut EntityValue, run_id: &str) -> Result<(), LibError> {
    let Some(run) = one(facade, "moqui.agent.AgentRun", "agentRunId", run_id)? else {
        return Ok(());
    };
    let tokens = basic_i64(&run, "inputTokens") + basic_i64(&run, "outputTokens");
    session.set("usedTokens", Value::I64(basic_i64(session, "usedTokens") + tokens));
    let cost = |row: &EntityValue, field: &str| text(row, field).parse::<f64>().unwrap_or(0.0);
    let used = cost(session, "usedCost") + cost(&run, "cost");
    session.set("usedCost", Value::string(format!("{used:.4}")));
    Ok(())
}

/// Whether the session's totals reached its cap (§2.11).
fn over_cap(session: &EntityValue) -> bool {
    let cap_tokens = basic_i64(session, "capTokens");
    let cap_cost = text(session, "capCost").parse::<f64>().unwrap_or(0.0);
    (cap_tokens > 0 && basic_i64(session, "usedTokens") >= cap_tokens)
        || (cap_cost > 0.0 && text(session, "usedCost").parse::<f64>().unwrap_or(0.0) >= cap_cost)
}
