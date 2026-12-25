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

//! An MCP client's hold on a presenter, on the in-memory database with the rows of a call: its host, a director and a
//! member who directs nothing, a presenter profile and a live session. No browser worker is connected, so a host's
//! start gets as far as the worker (busy) and no further.

use std::sync::Arc;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;

use super::{card_sender, control, let_go_lapsed, start, stop, take_hold, wait_live, KEY_PREFIX};
use crate::presenter::services::text;
use crate::presenter::{REQUEST, SESSION};

const HOST: &str = "pc.host";
const DIRECTOR: &str = "pc.director";
const MEMBER: &str = "pc.member";
const CHAT_USER: &str = "pc.chat";
/// An AgentAdmin in no call.
const ADMIN: &str = "pc.admin";

struct Bed {
    ctx: ExecutionContext,
    factory: Arc<ExecutionContextFactory>,
    facade: EntityFacade,
}

fn stamp(minutes_ago: i64) -> Value {
    moqui_core::user::stamp_value(moqui_core::user::now_millis() - minutes_ago * 60_000)
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, Value)]) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut value = facade.make_value(entity).unwrap();
    for (field, value_of) in fields {
        value.set(*field, value_of.clone());
    }
    value.create(facade).unwrap();
}

fn s(text: &str) -> Value {
    Value::string(text)
}

/// Call C1 (room R1) with presenter session P1 live, its host, a director of P1 and a member; call C2 (room R2) with
/// the same host and no presenter. The presenter is on, with a hold let go after 5 minutes.
fn bed() -> Bed {
    let ctx = ExecutionContextFactory::test_context_in(
        r#"<moqui-conf><calls><presenter enabled="true" mcp-hold-minutes="5"/></calls></moqui-conf>"#,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    ctx.factory().set_entity(facade.clone());
    let entered = ctx.enter();
    let failures = moqui_core::service::lint(&[
        moqui_core::context::framework_dir().join("service/org/moqui/agent/PresenterServices.xml")
    ])
    .unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    drop(entered);
    for user in [HOST, DIRECTOR, MEMBER, CHAT_USER, ADMIN, "pc.view"] {
        row(
            &facade,
            "moqui.security.UserAccount",
            &[("userId", s(user)), ("username", s(user))],
        );
    }
    row(
        &facade,
        "moqui.security.UserGroup",
        &[("userGroupId", s("PC_AGENT_USE"))],
    );
    row(
        &facade,
        "moqui.security.UserGroupPermission",
        &[
            ("userGroupId", s("PC_AGENT_USE")),
            ("userPermissionId", s("AgentUse")),
            ("fromDate", stamp(60)),
        ],
    );
    row(&facade, "moqui.security.UserGroup", &[("userGroupId", s("PC_ADMIN"))]);
    row(
        &facade,
        "moqui.security.UserGroupPermission",
        &[
            ("userGroupId", s("PC_ADMIN")),
            ("userPermissionId", s("AgentAdmin")),
            ("fromDate", stamp(60)),
        ],
    );
    row(
        &facade,
        "moqui.security.UserGroupMember",
        &[
            ("userGroupId", s("PC_ADMIN")),
            ("userId", s(ADMIN)),
            ("fromDate", stamp(60)),
        ],
    );
    for user in [HOST, DIRECTOR, MEMBER] {
        row(
            &facade,
            "moqui.security.UserGroupMember",
            &[
                ("userGroupId", s("PC_AGENT_USE")),
                ("userId", s(user)),
                ("fromDate", stamp(60)),
            ],
        );
    }
    row(
        &facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", s("PC_PROFILE")),
            ("agentName", s("Presenter")),
            ("surfaces", s("presenter")),
            ("chatUserId", s(CHAT_USER)),
            ("runAsUserId", s("pc.view")),
        ],
    );
    for (call, room) in [("C1", "R1"), ("C2", "R2")] {
        row(
            &facade,
            "moqui.call.CallSession",
            &[
                ("callSessionId", s(call)),
                ("chatRoomId", s(room)),
                ("statusId", s("CssActive")),
                ("encryptionMode", s("dtls-srtp")),
            ],
        );
        participant(&facade, &format!("{call}-H"), call, HOST, "CprHost");
    }
    participant(&facade, "C1-D", "C1", DIRECTOR, "CprMember");
    participant(&facade, "C1-M", "C1", MEMBER, "CprMember");
    row(
        &facade,
        SESSION,
        &[
            ("presenterSessionId", s("P1")),
            ("callSessionId", s("C1")),
            ("agentId", s("PC_PROFILE")),
            ("statusId", s("AgpnLive")),
            ("currentUrl", s("https://localhost:8443/qapps")),
            ("startDate", stamp(10)),
        ],
    );
    row(
        &facade,
        "moqui.agent.AgentPresenterDirector",
        &[
            ("agentPresenterDirectorId", s("P1-DIRECTOR")),
            ("presenterSessionId", s("P1")),
            ("userId", s(DIRECTOR)),
            ("fromDate", stamp(5)),
        ],
    );
    Bed {
        factory: Arc::clone(ctx.factory()),
        ctx,
        facade,
    }
}

fn participant(facade: &EntityFacade, id: &str, call: &str, user: &str, role: &str) {
    row(
        facade,
        "moqui.call.CallParticipant",
        &[
            ("callParticipantId", s(id)),
            ("callSessionId", s(call)),
            ("userId", s(user)),
            ("roleEnumId", s(role)),
            ("admissionStatusId", s("CasAdmitted")),
            ("identityKindEnumId", s("CikUser")),
        ],
    );
}

/// Run `body` signed in as `user`.
fn as_user<T>(user: &str, body: impl FnOnce() -> T) -> T {
    moqui_core::user::internal_login_user(user).unwrap();
    let out = body();
    moqui_core::user::logout().unwrap();
    out
}

/// The requests of P1 by status, as `(requester, status, agentRunId)`.
fn requests(bed: &Bed) -> Vec<(String, String, String)> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    bed.facade
        .find(REQUEST)
        .unwrap()
        .eq("presenterSessionId", s("P1"))
        .order_by("requestDate", false)
        .use_cache(false)
        .list()
        .unwrap()
        .values()
        .iter()
        .map(|row| {
            (
                text(row, "requestedByUserId"),
                text(row, "statusId"),
                text(row, "agentRunId"),
            )
        })
        .collect()
}

fn set_request(bed: &Bed, key: &str, field: &str, value: Value) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    bed.facade
        .find(REQUEST)
        .unwrap()
        .eq("agentRunId", s(key))
        .update_all([(field.to_string(), value)])
        .unwrap();
}

fn session_status(bed: &Bed) -> String {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    bed.facade
        .find(SESSION)
        .unwrap()
        .eq("presenterSessionId", s("P1"))
        .use_cache(false)
        .one()
        .unwrap()
        .map(|row| text(&row, "statusId"))
        .unwrap_or_default()
}

fn start_request(user: &str, call: &str) -> moqui_llm::presenter::ControlStart {
    moqui_llm::presenter::ControlStart {
        user_id: user.to_string(),
        call_session_id: call.to_string(),
        ..Default::default()
    }
}

#[test]
fn only_a_host_of_the_call_starts_one() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    // a member of the call is no host: start#PresenterSession's own refusal
    let refused = as_user(MEMBER, || start(&bed.factory, &start_request(MEMBER, "C2")));
    assert_eq!(refused.unwrap_err(), "Call not found");
    let refused = as_user(MEMBER, || start(&bed.factory, &start_request(MEMBER, "C1")));
    assert_eq!(refused.unwrap_err(), "Call not found");
    // the host passes the host check and the profile's (their only one), and gets as far as the worker
    let busy = as_user(HOST, || start(&bed.factory, &start_request(HOST, "C2"))).unwrap_err();
    assert!(busy.starts_with("No browser worker can take a presenter now"), "{busy}");
    // a start as someone else than the caller is refused
    let other = as_user(HOST, || start(&bed.factory, &start_request(MEMBER, "C2"))).unwrap_err();
    assert!(other.contains("signed-in caller"), "{other}");
}

#[test]
fn a_hold_is_taken_on_a_free_live_session_by_one_who_directs_it() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    // a member who directs nothing gets none, and no request is made
    let refused = as_user(MEMBER, || control(&bed.factory, MEMBER, None, true)).unwrap_err();
    assert!(refused.starts_with("You direct no presenter"), "{refused}");
    assert_eq!(
        as_user(MEMBER, || control(&bed.factory, MEMBER, Some("P1"), true)).unwrap_err(),
        "Presenter not found"
    );
    assert!(requests(&bed).is_empty());
    // the director takes a hold, keyed for the browser provider, and a second call finds the same one
    let held = as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None, true)).unwrap();
    assert!(held.key.starts_with(KEY_PREFIX), "{held:?}");
    assert_eq!(
        (
            held.presenter_session_id.as_str(),
            held.room_id.as_str(),
            held.status.as_str()
        ),
        ("P1", "R1", "AgpnLive")
    );
    assert!(held.local, "a session with no owner node is this node's");
    let again = as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, Some("P1"), true)).unwrap();
    assert_eq!(again.key, held.key);
    assert_eq!(
        requests(&bed),
        [(DIRECTOR.to_string(), "AgpqRunning".to_string(), held.key.clone())]
    );
    // the session is busy with the director's hold: the host gets no second one
    let busy = as_user(HOST, || control(&bed.factory, HOST, Some("P1"), true)).unwrap_err();
    assert!(busy.contains("working on the call's requests"), "{busy}");
}

#[test]
fn a_hold_is_refused_while_the_queue_works_or_the_presenter_is_paused() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        REQUEST,
        &[
            ("presenterRequestId", s("Q1")),
            ("presenterSessionId", s("P1")),
            ("requestedByUserId", s(MEMBER)),
            ("statusId", s("AgpqQueued")),
            ("requestDate", stamp(1)),
        ],
    );
    let busy = as_user(HOST, || control(&bed.factory, HOST, None, true)).unwrap_err();
    assert!(busy.contains("working on the call's requests"), "{busy}");
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        bed.facade
            .find(REQUEST)
            .unwrap()
            .eq("presenterRequestId", s("Q1"))
            .update_all([("statusId".to_string(), s("AgpqDropped"))])
            .unwrap();
        bed.facade
            .find(SESSION)
            .unwrap()
            .eq("presenterSessionId", s("P1"))
            .update_all([("statusId".to_string(), s("AgpnPaused"))])
            .unwrap();
    }
    let paused = as_user(HOST, || control(&bed.factory, HOST, None, true)).unwrap_err();
    assert!(paused.contains("not live (AgpnPaused)"), "{paused}");
}

#[test]
fn a_hold_is_let_go_when_its_holder_no_longer_directs_or_it_lapses() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let held = as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None, true)).unwrap();
    // the host revokes the director: their next call finds nothing, and the hold is done
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        bed.facade
            .find("moqui.agent.AgentPresenterDirector")
            .unwrap()
            .eq("agentPresenterDirectorId", s("P1-DIRECTOR"))
            .update_all([("thruDate".to_string(), stamp(1))])
            .unwrap();
    }
    assert_eq!(
        as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None, true)).unwrap_err(),
        "Presenter not found"
    );
    assert_eq!(
        requests(&bed),
        [(DIRECTOR.to_string(), "AgpqDone".to_string(), held.key.clone())]
    );
    // the host's hold, with no call for longer than mcp-hold-minutes, is let go by the minute check
    let host = as_user(HOST, || control(&bed.factory, HOST, None, true)).unwrap();
    set_request(&bed, &host.key, "lastCallDate", stamp(4));
    let_go_lapsed(&bed.factory, &bed.facade, "P1").unwrap();
    assert!(requests(&bed).contains(&(HOST.to_string(), "AgpqRunning".to_string(), host.key.clone())));
    set_request(&bed, &host.key, "lastCallDate", stamp(6));
    let_go_lapsed(&bed.factory, &bed.facade, "P1").unwrap();
    assert!(requests(&bed).contains(&(HOST.to_string(), "AgpqDone".to_string(), host.key.clone())));
    // and a lapsed hold is not found by its holder's next call, which takes a new one
    let renewed = as_user(HOST, || control(&bed.factory, HOST, None, true)).unwrap();
    assert_ne!(renewed.key, host.key);
}

#[test]
fn stop_ends_for_a_host_and_lets_go_for_a_director() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let held = as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None, true)).unwrap();
    let said = as_user(DIRECTOR, || stop(&bed.factory, DIRECTOR, None)).unwrap();
    assert!(
        said.starts_with("Only a host of the call ends the presentation"),
        "{said}"
    );
    assert_eq!(
        requests(&bed),
        [(DIRECTOR.to_string(), "AgpqDone".to_string(), held.key.clone())]
    );
    assert_eq!(session_status(&bed), "AgpnLive");
    // a member who holds nothing and controls nothing stops nothing
    assert!(as_user(MEMBER, || stop(&bed.factory, MEMBER, None)).is_err());
    // the host stops it while another's hold runs, with no hold of their own
    as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None, true)).unwrap();
    let ended = as_user(HOST, || stop(&bed.factory, HOST, None)).unwrap();
    assert_eq!(ended, "The presentation ended (session P1).");
    assert_eq!(session_status(&bed), "AgpnEnded");
    assert!(
        requests(&bed).iter().all(|(_, status, _)| status != "AgpqRunning"),
        "{:?}",
        requests(&bed)
    );
}

#[test]
fn the_cards_sender_is_the_profiles_chat_user_of_the_rooms_live_presenter() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    assert_eq!(card_sender(&bed.facade, "R1").as_deref(), Some(CHAT_USER));
    assert_eq!(card_sender(&bed.facade, "R2"), None, "no presenter in C2");
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        bed.facade
            .find(SESSION)
            .unwrap()
            .eq("presenterSessionId", s("P1"))
            .update_all([("statusId".to_string(), s("AgpnEnded"))])
            .unwrap();
    }
    assert_eq!(card_sender(&bed.facade, "R1"), None, "an ended presenter posts nothing");
}

fn set_session(bed: &Bed, id: &str, field: &str, value: Value) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    bed.facade
        .find(SESSION)
        .unwrap()
        .eq("presenterSessionId", s(id))
        .update_all([(field.to_string(), value)])
        .unwrap();
}

#[test]
fn a_browser_command_goes_only_to_a_running_hold_of_its_user() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let read = moqui_llm::browser::BrowserCommand::Read { max_chars: None };
    let held = as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None, true)).unwrap();
    let commanded = |key: &str, user: &str| crate::presenter::commanded(&bed.factory, &bed.facade, key, user, &read);
    assert_eq!(commanded(&held.key, DIRECTOR).map(|(id, _)| id), Ok("P1".to_string()));
    assert!(commanded(&held.key, HOST).is_err(), "another user's key sends nothing");
    // let go (the director's stop): the key sends nothing more, whatever the next request does with the browser
    as_user(DIRECTOR, || stop(&bed.factory, DIRECTOR, None)).unwrap();
    assert_eq!(
        commanded(&held.key, DIRECTOR).map(|(id, _)| id),
        Err(moqui_llm::browser::BrowserError::NoSession)
    );
}

#[test]
fn a_hosts_cancel_keeps_the_client_from_taking_the_hold_again_for_a_while() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let held = as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None, true)).unwrap();
    let request_id = held.key.trim_start_matches(KEY_PREFIX).to_string();
    as_user(HOST, || {
        let out = moqui_core::service::call::sync_with_owned(
            "org.moqui.agent.PresenterServices.cancel#PresenterRequest",
            std::collections::BTreeMap::from([("presenterRequestId".to_string(), s(&request_id))]),
            &moqui_core::service::call::CallOptions {
                disable_authz: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(!out.contains_key("reasonCode"), "{out:?}");
    });
    assert_eq!(
        requests(&bed),
        [(DIRECTOR.to_string(), "AgpqCancelled".to_string(), held.key.clone())]
    );
    let refused = as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None, true)).unwrap_err();
    assert!(
        refused.starts_with("A host of the call cancelled your direction"),
        "{refused}"
    );
    // the host is not kept out by the director's cancel
    let host = as_user(HOST, || control(&bed.factory, HOST, None, true)).unwrap();
    as_user(HOST, || stop(&bed.factory, HOST, Some("P1"))).unwrap();
    assert!(!host.key.is_empty());
    // after mcp-hold-minutes the director may take one again (a cancelled session reopened for the test)
    set_session(&bed, "P1", "statusId", s("AgpnLive"));
    set_session(&bed, "P1", "endDate", Value::Null);
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        bed.facade
            .find(REQUEST)
            .unwrap()
            .eq("agentRunId", s(&held.key))
            .update_all([("endDate".to_string(), stamp(6))])
            .unwrap();
    }
    assert!(as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None, true)).is_ok());
}

#[test]
fn a_start_waits_while_starting_and_fails_when_it_ended() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        SESSION,
        &[
            ("presenterSessionId", s("P2")),
            ("callSessionId", s("C2")),
            ("agentId", s("PC_PROFILE")),
            ("statusId", s("AgpnStarting")),
            ("startDate", stamp(0)),
        ],
    );
    let hold = take_hold(&bed.facade, "P2", HOST, true).unwrap().unwrap();
    let wait = std::time::Duration::from_millis(300);
    let started = wait_live(&bed.factory, &bed.facade, &hold, "P2", wait).unwrap();
    assert_eq!(started.status, "AgpnStarting", "still starting after the wait");
    set_session(&bed, "P2", "statusId", s("AgpnPaused"));
    let paused = wait_live(&bed.factory, &bed.facade, &hold, "P2", wait).unwrap();
    assert_eq!(
        paused.status, "AgpnPaused",
        "a start the call tab moved on is still a start"
    );
    set_session(&bed, "P2", "statusId", s("AgpnEnded"));
    set_session(&bed, "P2", "endReason", s("callFailed"));
    let ended = wait_live(&bed.factory, &bed.facade, &hold, "P2", wait).unwrap_err();
    assert_eq!(ended, "The presenter ended as it started (callFailed)");
    let status = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        bed.facade
            .find(REQUEST)
            .unwrap()
            .eq("agentRunId", s(&text(&hold, "agentRunId")))
            .one()
            .unwrap()
            .map(|row| text(&row, "statusId"))
    };
    assert_eq!(status.as_deref(), Some("AgpqDone"), "its hold is let go");
    // an ended session takes no start's hold
    assert!(take_hold(&bed.facade, "P2", HOST, true).unwrap().is_err());
}

#[test]
fn a_users_duplicate_holds_are_settled_to_the_newest() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    for (id, minutes_ago) in [("H1", 2), ("H2", 1)] {
        row(
            &bed.facade,
            REQUEST,
            &[
                ("presenterRequestId", s(id)),
                ("presenterSessionId", s("P1")),
                ("requestedByUserId", s(DIRECTOR)),
                ("statusId", s("AgpqRunning")),
                ("agentRunId", s(&format!("{KEY_PREFIX}{id}"))),
                ("requestDate", stamp(minutes_ago)),
                ("lastCallDate", stamp(minutes_ago)),
            ],
        );
    }
    let held = as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None, true)).unwrap();
    assert_eq!(held.key, format!("{KEY_PREFIX}H2"));
    let mut found = requests(&bed);
    found.sort_by(|left, right| left.2.cmp(&right.2));
    assert_eq!(
        found,
        [
            (DIRECTOR.to_string(), "AgpqDone".to_string(), format!("{KEY_PREFIX}H1")),
            (
                DIRECTOR.to_string(),
                "AgpqRunning".to_string(),
                format!("{KEY_PREFIX}H2")
            ),
        ]
    );
}

#[test]
fn a_session_another_node_works_is_not_local_and_no_new_hold_is_taken_unasked() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    assert_eq!(
        as_user(HOST, || control(&bed.factory, HOST, None, false)).unwrap_err(),
        "You hold no presenter now"
    );
    assert!(requests(&bed).is_empty());
    set_session(&bed, "P1", "ownerInstanceId", s("another-node"));
    let held = as_user(HOST, || control(&bed.factory, HOST, None, true)).unwrap();
    assert!(!held.local, "{held:?}");
}

#[test]
fn an_admins_stop_reaches_only_a_session_it_names() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    assert_eq!(
        as_user(ADMIN, || stop(&bed.factory, ADMIN, None)).unwrap_err(),
        "You direct no presenter to stop"
    );
    assert_eq!(session_status(&bed), "AgpnLive");
    assert_eq!(
        as_user(ADMIN, || stop(&bed.factory, ADMIN, Some("P1"))).unwrap(),
        "The presentation ended (session P1)."
    );
}

#[test]
fn the_queue_starts_nothing_beside_a_hold() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let held = as_user(HOST, || control(&bed.factory, HOST, None, true)).unwrap();
    row(
        &bed.facade,
        REQUEST,
        &[
            ("presenterRequestId", s("Q1")),
            ("presenterSessionId", s("P1")),
            ("requestedByUserId", s(DIRECTOR)),
            ("statusId", s("AgpqQueued")),
            ("requestDate", stamp(0)),
        ],
    );
    assert!(crate::presenter::services::claim_next(&bed.facade, "P1")
        .unwrap()
        .is_none());
    set_request(&bed, &held.key, "statusId", s("AgpqDone"));
    let (_, claimed) = crate::presenter::services::claim_next(&bed.facade, "P1")
        .unwrap()
        .unwrap();
    assert_eq!(
        (text(&claimed, "presenterRequestId"), text(&claimed, "statusId")),
        ("Q1".to_string(), "AgpqRunning".to_string())
    );
}

#[test]
fn a_directors_requests_end_with_the_grant_and_an_approved_ask_goes_on() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let request = |id: &str, user: &str, status: &str, ask: &str, minutes_ago: i64| {
        row(
            &bed.facade,
            REQUEST,
            &[
                ("presenterRequestId", s(id)),
                ("presenterSessionId", s("P1")),
                ("requestedByUserId", s(user)),
                ("statusId", s(status)),
                ("isAsk", s(ask)),
                ("agentRunId", s(&format!("RUN-{id}"))),
                ("requestDate", stamp(minutes_ago)),
            ],
        );
    };
    let read = moqui_llm::browser::BrowserCommand::Read { max_chars: None };
    let commanded = |run: &str, user: &str| {
        crate::presenter::commanded(&bed.factory, &bed.facade, run, user, &read).map(|(session, _)| session)
    };
    request("Q1", DIRECTOR, "AgpqRunning", "N", 5);
    request("Q2", DIRECTOR, "AgpqQueued", "N", 4);
    request("Q3", MEMBER, "AgpqQueued", "Y", 3);
    assert_eq!(commanded("RUN-Q1", DIRECTOR), Ok("P1".to_string()));
    crate::presenter::services::TEST_START.with(|start| start.set(Some(fake_start)));
    presenter_service(
        HOST,
        "revoke#PresenterDirector",
        &[("presenterSessionId", "P1"), ("userId", DIRECTOR)],
    );
    assert_eq!(request_of(&bed, "Q1").0, "AgpqCancelled");
    assert_eq!(request_of(&bed, "Q2").0, "AgpqDropped");
    // the member's ask, which a host approved, is next, and its run works the browser
    assert_eq!(request_of(&bed, "Q3").0, "AgpqRunning");
    assert_eq!(commanded("RUN-Q3", MEMBER), Ok("P1".to_string()));
    // removed from the call their ask ends too, at its next command, with what of theirs waits
    request("Q6", MEMBER, "AgpqQueued", "Y", 2);
    let admission = |status: &str| {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        bed.facade
            .find("moqui.call.CallParticipant")
            .unwrap()
            .eq("callSessionId", s("C1"))
            .eq("userId", s(MEMBER))
            .update_all([("admissionStatusId".to_string(), s(status))])
            .unwrap();
    };
    admission("CasRevoked");
    assert!(matches!(
        commanded("RUN-Q3", MEMBER),
        Err(moqui_llm::browser::BrowserError::Refused(why)) if why.contains("no longer in the call")
    ));
    assert_eq!(request_of(&bed, "Q3").0, "AgpqCancelled");
    assert_eq!(request_of(&bed, "Q6").0, "AgpqDropped");
    admission("CasAdmitted");
    // one whose leave ended in another way: the next command, and the queue, see it
    request("Q4", DIRECTOR, "AgpqRunning", "N", 2);
    assert!(matches!(
        commanded("RUN-Q4", DIRECTOR),
        Err(moqui_llm::browser::BrowserError::Refused(_))
    ));
    set_request_by_id(&bed, "Q4", "statusId", s("AgpqQueued"));
    request("Q5", HOST, "AgpqQueued", "N", 1);
    crate::presenter::services::start_next_here(&bed.factory, &bed.facade, "P1");
    crate::presenter::services::TEST_START.with(|start| start.set(None));
    assert_eq!(request_of(&bed, "Q4").0, "AgpqDropped");
    assert_eq!(request_of(&bed, "Q5").0, "AgpqRunning");
}

/// A request's run as the queue starts it, in place of the presenter's: its run id from the request's.
fn fake_start(
    _factory: &Arc<ExecutionContextFactory>,
    run: &moqui_llm::presenter::PresenterRun,
) -> Result<(String, moqui_llm::run::RunState), String> {
    match run.text.as_str() {
        "fail to start" => Err("no model".to_string()),
        "over the quota" => Ok((format!("RUN-{}", run.request_id), moqui_llm::run::RunState::Rejected)),
        _ => Ok((format!("RUN-{}", run.request_id), moqui_llm::run::RunState::Submitted)),
    }
}

/// A start during which a host cancels the request.
fn cancelled_while_starting(
    factory: &Arc<ExecutionContextFactory>,
    run: &moqui_llm::presenter::PresenterRun,
) -> Result<(String, moqui_llm::run::RunState), String> {
    let facade = factory.entity().unwrap();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    facade
        .find(REQUEST)
        .unwrap()
        .eq("presenterRequestId", s(&run.request_id))
        .update_all([("statusId".to_string(), s("AgpqCancelled"))])
        .unwrap();
    Ok((format!("RUN-{}", run.request_id), moqui_llm::run::RunState::Submitted))
}

/// `(status, agentRunId, outcome)` of the request `id`.
fn request_of(bed: &Bed, id: &str) -> (String, String, String) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let row = bed
        .facade
        .find(REQUEST)
        .unwrap()
        .eq("presenterRequestId", s(id))
        .use_cache(false)
        .one()
        .unwrap()
        .unwrap();
    (text(&row, "statusId"), text(&row, "agentRunId"), text(&row, "outcome"))
}

fn presenter_service(
    user: &str,
    verb_noun: &str,
    parameters: &[(&str, &str)],
) -> std::collections::BTreeMap<String, Value> {
    as_user(user, || {
        let out = moqui_core::service::call::sync_with_owned(
            &format!("org.moqui.agent.PresenterServices.{verb_noun}"),
            parameters
                .iter()
                .map(|(name, value)| ((*name).to_string(), s(value)))
                .collect(),
            &moqui_core::service::call::CallOptions {
                disable_authz: true,
                ..Default::default()
            },
        )
        .unwrap();
        let errors = ExecutionContext::with_current(|ec| {
            let errors = ec.message().errors().join("; ");
            ec.message().clear_errors();
            errors
        })
        .unwrap_or_default();
        assert!(errors.is_empty(), "{verb_noun}: {errors}");
        out
    })
}

#[test]
fn a_request_and_a_cancel_move_the_queue_once_their_transaction_commits() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    crate::presenter::services::TEST_START.with(|start| start.set(Some(fake_start)));
    // request#Presenter queues it in the service's transaction; the queue claims it once that commits
    let out = presenter_service(
        HOST,
        "request#Presenter",
        &[("presenterSessionId", "P1"), ("requestText", "open the dashboard")],
    );
    let first = moqui_lib::object::to_plain_string(&out["presenterRequestId"]);
    assert_eq!(
        request_of(&bed, &first),
        ("AgpqRunning".to_string(), format!("RUN-{first}"), String::new())
    );
    let out = presenter_service(
        DIRECTOR,
        "request#Presenter",
        &[("presenterSessionId", "P1"), ("requestText", "show the west")],
    );
    let second = moqui_lib::object::to_plain_string(&out["presenterRequestId"]);
    assert_eq!(request_of(&bed, &second).0, "AgpqQueued", "one runs at a time");
    // a host cancels the running one: the next starts
    presenter_service(HOST, "cancel#PresenterRequest", &[("presenterRequestId", &first)]);
    assert_eq!(request_of(&bed, &first).0, "AgpqCancelled");
    assert_eq!(
        request_of(&bed, &second),
        ("AgpqRunning".to_string(), format!("RUN-{second}"), String::new())
    );
    crate::presenter::services::TEST_START.with(|start| start.set(None));
}

#[test]
fn a_claimed_request_that_does_not_start_fails_and_one_cancelled_meanwhile_keeps_no_run() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    for (id, text_of, minutes_ago) in [("Q1", "fail to start", 2), ("Q2", "go on", 1)] {
        row(
            &bed.facade,
            REQUEST,
            &[
                ("presenterRequestId", s(id)),
                ("presenterSessionId", s("P1")),
                ("requestedByUserId", s(HOST)),
                ("requestText", s(text_of)),
                ("statusId", s("AgpqQueued")),
                ("requestDate", stamp(minutes_ago)),
            ],
        );
    }
    crate::presenter::services::TEST_START.with(|start| start.set(Some(fake_start)));
    crate::presenter::services::start_next_here(&bed.factory, &bed.facade, "P1");
    let (status, run, outcome) = request_of(&bed, "Q1");
    assert_eq!((status.as_str(), run.as_str()), ("AgpqFailed", ""));
    assert!(outcome.contains("no model"), "{outcome}");
    assert_eq!(request_of(&bed, "Q2").0, "AgpqRunning", "the next one starts");
    // a request a host cancels while its run starts keeps its Cancelled, and no run is tied to it
    set_request_by_id(&bed, "Q2", "statusId", s("AgpqDone"));
    row(
        &bed.facade,
        REQUEST,
        &[
            ("presenterRequestId", s("Q3")),
            ("presenterSessionId", s("P1")),
            ("requestedByUserId", s(HOST)),
            ("statusId", s("AgpqQueued")),
            ("requestDate", stamp(0)),
        ],
    );
    crate::presenter::services::TEST_START.with(|start| start.set(Some(cancelled_while_starting)));
    crate::presenter::services::start_next_here(&bed.factory, &bed.facade, "P1");
    assert_eq!(
        request_of(&bed, "Q3"),
        ("AgpqCancelled".to_string(), String::new(), String::new())
    );
    crate::presenter::services::TEST_START.with(|start| start.set(None));
}

fn set_request_by_id(bed: &Bed, id: &str, field: &str, value: Value) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    bed.facade
        .find(REQUEST)
        .unwrap()
        .eq("presenterRequestId", s(id))
        .update_all([(field.to_string(), value)])
        .unwrap();
}

#[test]
fn a_hold_is_let_go_only_while_it_runs_and_its_last_call_is_still_old() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let held = as_user(HOST, || control(&bed.factory, HOST, None, true)).unwrap();
    let hold = |bed: &Bed| {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        bed.facade
            .find(REQUEST)
            .unwrap()
            .eq("agentRunId", s(&held.key))
            .use_cache(false)
            .one()
            .unwrap()
            .unwrap()
    };
    // read as lapsed, then a call came: the lapse lets nothing go
    set_request(&bed, &held.key, "lastCallDate", stamp(6));
    let stale = hold(&bed);
    set_request(&bed, &held.key, "lastCallDate", stamp(0));
    assert!(!super::let_go(&bed.factory, &bed.facade, &stale, Some(super::hold_cutoff())).unwrap());
    assert_eq!(
        hold(&bed)
            .get("statusId")
            .map(moqui_lib::object::to_plain_string)
            .as_deref(),
        Some("AgpqRunning")
    );
    // a hold with no call yet lapses from its start
    set_request(&bed, &held.key, "lastCallDate", Value::Null);
    set_request(&bed, &held.key, "startDate", stamp(6));
    assert!(super::let_go(&bed.factory, &bed.facade, &hold(&bed), Some(super::hold_cutoff())).unwrap());
    // one no longer running (a host's cancel) keeps its status
    set_request(&bed, &held.key, "statusId", s("AgpqCancelled"));
    assert!(!super::let_go(&bed.factory, &bed.facade, &hold(&bed), None).unwrap());
    assert_eq!(
        hold(&bed)
            .get("statusId")
            .map(moqui_lib::object::to_plain_string)
            .as_deref(),
        Some("AgpqCancelled")
    );
}

#[test]
fn a_host_who_cancels_their_own_hold_may_take_one_again() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let held = as_user(HOST, || control(&bed.factory, HOST, None, true)).unwrap();
    let request_id = held.key.trim_start_matches(KEY_PREFIX).to_string();
    presenter_service(HOST, "cancel#PresenterRequest", &[("presenterRequestId", &request_id)]);
    let again = as_user(HOST, || control(&bed.factory, HOST, None, true)).unwrap();
    assert_ne!(again.key, held.key);
}

#[test]
fn a_start_whose_session_ended_before_its_hold_says_it_ended() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    set_session(&bed, "P1", "statusId", s("AgpnEnded"));
    set_session(&bed, "P1", "endReason", s("callFailed"));
    assert_eq!(
        take_hold(&bed.facade, "P1", HOST, true).unwrap().unwrap_err(),
        "The presenter ended as it started (callFailed)"
    );
    assert!(requests(&bed).is_empty());
}

/// An agent run of `user` in `state`, as a request's run.
fn agent_run(bed: &Bed, run_id: &str, user: &str, state: moqui_llm::run::RunState) {
    row(
        &bed.facade,
        "moqui.agent.AgentRun",
        &[
            ("agentRunId", s(run_id)),
            ("userId", s(user)),
            ("agentId", s("PC_PROFILE")),
            ("statusId", s(state.status_id())),
            ("cancelRequested", s("N")),
        ],
    );
}

fn cancel_requested(bed: &Bed, run_id: &str) -> String {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    bed.facade
        .find("moqui.agent.AgentRun")
        .unwrap()
        .eq("agentRunId", s(run_id))
        .use_cache(false)
        .one()
        .unwrap()
        .map(|row| text(&row, "cancelRequested"))
        .unwrap_or_default()
}

#[test]
fn a_cancel_stops_the_run_tied_since_its_request_was_read() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        REQUEST,
        &[
            ("presenterRequestId", s("R1")),
            ("presenterSessionId", s("P1")),
            ("requestedByUserId", s(HOST)),
            ("statusId", s("AgpqRunning")),
            ("requestDate", stamp(0)),
        ],
    );
    let read = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        bed.facade
            .find(REQUEST)
            .unwrap()
            .eq("presenterRequestId", s("R1"))
            .one()
            .unwrap()
            .unwrap()
    };
    // its run is tied after the pause read the request with no run
    agent_run(&bed, "RUN-R1", HOST, moqui_llm::run::RunState::Submitted);
    set_request_by_id(&bed, "R1", "agentRunId", s("RUN-R1"));
    crate::presenter::services::settle_request(&bed.facade, &read, "AgpqCancelled", None).unwrap();
    assert_eq!(request_of(&bed, "R1").0, "AgpqCancelled");
    assert_eq!(
        cancel_requested(&bed, "RUN-R1"),
        "Y",
        "the run tied meanwhile is cancelled"
    );
}

#[test]
fn the_minute_check_settles_a_request_whose_run_ended_unseen() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    agent_run(&bed, "RUN-DONE", HOST, moqui_llm::run::RunState::Completed);
    agent_run(&bed, "RUN-JUST-DONE", HOST, moqui_llm::run::RunState::Failed);
    agent_run(&bed, "RUN-WORKING", HOST, moqui_llm::run::RunState::Working);
    for (run, minutes_ago) in [("RUN-DONE", 2), ("RUN-JUST-DONE", 0)] {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        bed.facade
            .find("moqui.agent.AgentRun")
            .unwrap()
            .eq("agentRunId", s(run))
            .update_all([("endedDate".to_string(), stamp(minutes_ago))])
            .unwrap();
    }
    for (id, run, minutes_ago) in [
        ("R-GONE", "RUN-GONE", 0),
        ("R-DONE", "RUN-DONE", 0),
        ("R-JUST-DONE", "RUN-JUST-DONE", 0),
        ("R-STUCK", "", 3),
        ("R-CLAIMED", "", 0),
        ("R-WORKING", "RUN-WORKING", 0),
        ("R-HOLD", "mcp:R-HOLD", 30),
    ] {
        row(
            &bed.facade,
            REQUEST,
            &[
                ("presenterRequestId", s(id)),
                ("presenterSessionId", s("P1")),
                ("requestedByUserId", s(HOST)),
                ("statusId", s("AgpqRunning")),
                ("agentRunId", s(run)),
                ("requestDate", stamp(minutes_ago)),
                ("startDate", stamp(minutes_ago)),
                ("lastCallDate", stamp(0)),
            ],
        );
    }
    crate::presenter::services::settle_orphaned(&bed.factory, &bed.facade, "P1").unwrap();
    for (id, status) in [
        ("R-GONE", "AgpqFailed"),
        ("R-DONE", "AgpqDone"),
        ("R-JUST-DONE", "AgpqRunning"),
        ("R-STUCK", "AgpqFailed"),
        ("R-CLAIMED", "AgpqRunning"),
        ("R-WORKING", "AgpqRunning"),
        ("R-HOLD", "AgpqRunning"),
    ] {
        assert_eq!(request_of(&bed, id).0, status, "{id}");
    }
}

#[test]
fn a_run_is_tied_to_its_request_before_it_is_submitted_and_one_refused_as_made_fails_it() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    for (id, text_of, minutes_ago) in [("Q1", "over the quota", 2), ("Q2", "go on", 1)] {
        row(
            &bed.facade,
            REQUEST,
            &[
                ("presenterRequestId", s(id)),
                ("presenterSessionId", s("P1")),
                ("requestedByUserId", s(HOST)),
                ("requestText", s(text_of)),
                ("statusId", s("AgpqQueued")),
                ("requestDate", stamp(minutes_ago)),
            ],
        );
    }
    crate::presenter::services::TEST_SUBMITTED.with(|submitted| submitted.borrow_mut().clear());
    crate::presenter::services::TEST_START.with(|start| start.set(Some(fake_start)));
    crate::presenter::services::start_next_here(&bed.factory, &bed.facade, "P1");
    crate::presenter::services::TEST_START.with(|start| start.set(None));
    // refused as it was made: the request fails at once and is never submitted; the next one starts
    let (status, _, outcome) = request_of(&bed, "Q1");
    assert_eq!(status, "AgpqFailed");
    assert!(outcome.contains("AgrRejected"), "{outcome}");
    assert_eq!(request_of(&bed, "Q2").0, "AgpqRunning");
    let submitted = crate::presenter::services::TEST_SUBMITTED.with(|submitted| submitted.borrow().clone());
    assert_eq!(
        submitted,
        [("RUN-Q2".to_string(), Some("Q2".to_string()))],
        "only Q2's run is submitted, and its request names it already"
    );
}
