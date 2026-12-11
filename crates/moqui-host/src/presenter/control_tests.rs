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

use super::{card_sender, control, let_go_lapsed, start, stop, KEY_PREFIX};
use crate::presenter::services::text;
use crate::presenter::{REQUEST, SESSION};

const HOST: &str = "pc.host";
const DIRECTOR: &str = "pc.director";
const MEMBER: &str = "pc.member";
const CHAT_USER: &str = "pc.chat";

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
    for user in [HOST, DIRECTOR, MEMBER, CHAT_USER, "pc.view"] {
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
    let refused = as_user(MEMBER, || control(&bed.factory, MEMBER, None)).unwrap_err();
    assert!(refused.starts_with("You direct no presenter"), "{refused}");
    assert_eq!(
        as_user(MEMBER, || control(&bed.factory, MEMBER, Some("P1"))).unwrap_err(),
        "Presenter not found"
    );
    assert!(requests(&bed).is_empty());
    // the director takes a hold, keyed for the browser provider, and a second call finds the same one
    let held = as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None)).unwrap();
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
    let again = as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, Some("P1"))).unwrap();
    assert_eq!(again.key, held.key);
    assert_eq!(
        requests(&bed),
        [(DIRECTOR.to_string(), "AgpqRunning".to_string(), held.key.clone())]
    );
    // the session is busy with the director's hold: the host gets no second one
    let busy = as_user(HOST, || control(&bed.factory, HOST, Some("P1"))).unwrap_err();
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
    let busy = as_user(HOST, || control(&bed.factory, HOST, None)).unwrap_err();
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
    let paused = as_user(HOST, || control(&bed.factory, HOST, None)).unwrap_err();
    assert!(paused.contains("not live (AgpnPaused)"), "{paused}");
}

#[test]
fn a_hold_is_let_go_when_its_holder_no_longer_directs_or_it_lapses() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let held = as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None)).unwrap();
    // the host revokes the director: their next call finds nothing, and the hold is done
    {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        bed.facade
            .find("moqui.agent.AgentPresenterDirector")
            .unwrap()
            .eq("presenterSessionId", s("P1"))
            .update_all([("thruDate".to_string(), stamp(0))])
            .unwrap();
    }
    assert_eq!(
        as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None)).unwrap_err(),
        "Presenter not found"
    );
    assert_eq!(
        requests(&bed),
        [(DIRECTOR.to_string(), "AgpqDone".to_string(), held.key.clone())]
    );
    // the host's hold, with no call for longer than mcp-hold-minutes, is let go by the minute check
    let host = as_user(HOST, || control(&bed.factory, HOST, None)).unwrap();
    set_request(&bed, &host.key, "lastCallDate", stamp(4));
    let_go_lapsed(&bed.factory, &bed.facade, "P1").unwrap();
    assert!(requests(&bed).contains(&(HOST.to_string(), "AgpqRunning".to_string(), host.key.clone())));
    set_request(&bed, &host.key, "lastCallDate", stamp(6));
    let_go_lapsed(&bed.factory, &bed.facade, "P1").unwrap();
    assert!(requests(&bed).contains(&(HOST.to_string(), "AgpqDone".to_string(), host.key.clone())));
    // and a lapsed hold is not found by its holder's next call, which takes a new one
    let renewed = as_user(HOST, || control(&bed.factory, HOST, None)).unwrap();
    assert_ne!(renewed.key, host.key);
}

#[test]
fn stop_ends_for_a_host_and_lets_go_for_a_director() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let held = as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None)).unwrap();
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
    as_user(DIRECTOR, || control(&bed.factory, DIRECTOR, None)).unwrap();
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
