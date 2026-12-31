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

//! Assist in calls (plans/archive/Machine-Learning.md §2.8) on the scripted fake provider and the in-memory database: a
//! director's request by their assistant's name runs as their Assist, and its answer is said on the call's Assist leg
//! a sentence at a time and posted in the call's chat; a member the host did not switch on, a guest even when
//! switched on, and a request to another name are not heard; a member the host switches on is. The streamed text is
//! said once, plain, sentence by sentence.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_lib::object::{to_plain_string, Value};
use serde_json::json;

use super::*;
use crate::provider::fake;
use crate::run::{self, observe, RunState};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;

const WAIT: Duration = Duration::from_secs(10);
const AGENT_USER: &str = "_AGENT_ASSIST_";

pub(crate) struct Bed {
    pub(crate) ctx: ExecutionContext,
    pub(crate) factory: Arc<ExecutionContextFactory>,
    pub(crate) facade: EntityFacade,
    pub(crate) endpoint: String,
}

pub(crate) fn bed(name: &str) -> Bed {
    let endpoint = format!("call-assist-{name}");
    let conf = format!(
        r#"<moqui-conf><llm-facade>
            <endpoint id="{endpoint}" protocol="fake"/>
            <model id="{endpoint}" endpoint="{endpoint}" name="fake-1" context-window="32768"/>
            <bind feature="assist" model="{endpoint}" reasoning="none"/>
        </llm-facade></moqui-conf>"#
    );
    let ctx = ExecutionContextFactory::test_context_in(
        &conf,
        moqui_core::service::ServicePools::inline(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    ctx.factory().set_entity(facade.clone());
    fake::clear(&endpoint);
    Bed {
        factory: Arc::clone(ctx.factory()),
        ctx,
        facade,
        endpoint,
    }
}

/// The framework's service files the tests call, in the entered context.
pub(crate) fn install() {
    let framework = moqui_core::context::framework_dir().join("service/org/moqui");
    let paths = vec![
        framework.join("chat/ChatServices.xml"),
        framework.join("ui/ShellServices.xml"),
        framework.join("EntityServices.xml"),
        framework.join("agent/AgentServices.xml"),
    ];
    let failures = moqui_core::service::lint(&paths).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
}

pub(crate) fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut value = facade.make_value(entity).unwrap();
    for (field, text) in fields {
        let typed = if *field == "fromDate" {
            Value::I64(text.parse().unwrap_or(0))
        } else {
            Value::string(*text)
        };
        value.set(*field, typed);
    }
    value.create(facade).unwrap();
}

pub(crate) fn set(facade: &EntityFacade, entity: &str, key: (&str, &str), field: &str, to: &str) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    facade
        .find(entity)
        .unwrap()
        .eq(key.0, Value::string(key.1))
        .update_all([(field.to_string(), Value::string(to))])
        .unwrap();
}

pub(crate) fn login(user_id: &str) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    moqui_core::user::internal_login_user(user_id).unwrap();
}

pub(crate) fn call(name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    let out = moqui_core::service::sync(name, &parameters).unwrap_or_else(|error| panic!("{name}: {error}"));
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("\n");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default();
    assert!(errors.is_empty(), "{name}: {errors}");
    out
}

pub(crate) fn field(out: &BTreeMap<String, Value>, key: &str) -> String {
    out.get(key).map(to_plain_string).unwrap_or_default()
}

/// Users with AgentUse; Assist's chat user and agent; a room of ann, bob, carl and Assist; call `call` in it with ann
/// its host, bob and carl members, gus a guest (switched on, as a row could be), each on a leg `<call>-<user>`, and
/// the Assist leg `<call>-AG`; Assist listening. Carl calls his assistant Pip. Out: the room.
pub(crate) fn call_with_assist(facade: &EntityFacade, call_id: &str) -> String {
    row(facade, "moqui.security.UserGroup", &[("userGroupId", "CALLERS")]);
    row(
        facade,
        "moqui.security.UserGroupPermission",
        &[
            ("userGroupId", "CALLERS"),
            ("userPermissionId", "AgentUse"),
            ("fromDate", "0"),
        ],
    );
    row(
        facade,
        "moqui.security.ArtifactGroup",
        &[("artifactGroupId", "CALLERS_ALL")],
    );
    for kind in ["AT_ENTITY", "AT_SERVICE"] {
        row(
            facade,
            "moqui.security.ArtifactGroupMember",
            &[
                ("artifactGroupId", "CALLERS_ALL"),
                ("artifactName", ".*"),
                ("nameIsPattern", "Y"),
                ("artifactTypeEnumId", kind),
            ],
        );
    }
    row(
        facade,
        "moqui.security.ArtifactAuthz",
        &[
            ("artifactAuthzId", "CALLERS_ALL_1"),
            ("userGroupId", "CALLERS"),
            ("artifactGroupId", "CALLERS_ALL"),
            ("authzTypeEnumId", "AUTHZT_ALLOW"),
            ("authzActionEnumId", "AUTHZA_ALL"),
        ],
    );
    for id in ["ann", "bob", "carl", "gus"] {
        row(
            facade,
            "moqui.security.UserAccount",
            &[("userId", id), ("username", id), ("userFullName", id)],
        );
        row(
            facade,
            "moqui.security.UserGroupMember",
            &[("userGroupId", "CALLERS"), ("userId", id), ("fromDate", "0")],
        );
    }
    row(
        facade,
        "moqui.security.UserPreference",
        &[
            ("userId", "carl"),
            ("preferenceKey", name::PREFERENCE),
            ("preferenceValue", "Pip"),
        ],
    );
    row(
        facade,
        "moqui.security.UserAccount",
        &[
            ("userId", AGENT_USER),
            ("username", "_agent_assist_"),
            ("userFullName", "Assist"),
        ],
    );
    row(
        facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "assist"),
            ("agentName", "Assist"),
            ("featureId", "assist"),
            ("surfaces", "drawer,chat"),
            ("chatUserId", AGENT_USER),
        ],
    );
    login("ann");
    let room = field(
        &call(
            "org.moqui.chat.ChatServices.create#Room",
            &[
                ("roomTypeEnumId", Value::string("private")),
                ("roomName", Value::string("Standup")),
                (
                    "memberUserIdList",
                    Value::List(vec![Value::string("bob"), Value::string("carl")]),
                ),
            ],
        ),
        "chatRoomId",
    );
    call(
        "org.moqui.chat.ChatServices.add#Member",
        &[
            ("chatRoomId", Value::string(&room)),
            ("userId", Value::string(AGENT_USER)),
            ("roleEnumId", Value::string("agent")),
        ],
    );
    row(
        facade,
        "moqui.call.CallSession",
        &[
            ("callSessionId", call_id),
            ("chatRoomId", &room),
            ("statusId", "CssActive"),
        ],
    );
    for (user, role, identity, director) in [
        ("ann", "CprHost", "CikLocal", "N"),
        ("bob", "CprMember", "CikLocal", "N"),
        ("carl", "CprMember", "CikLocal", "Y"),
        ("gus", "CprGuest", "CikGuest", "Y"),
        (AGENT_USER, "CprMember", "CikLocal", "N"),
    ] {
        let participant = format!("{call_id}-P-{user}");
        let leg = format!("{call_id}-{}", if user == AGENT_USER { "AG" } else { user });
        row(
            facade,
            "moqui.call.CallParticipant",
            &[
                ("callParticipantId", &participant),
                ("callSessionId", call_id),
                ("userId", user),
                ("roleEnumId", role),
                ("identityKindEnumId", identity),
                ("admissionStatusId", "CasAdmitted"),
                ("assistDirector", director),
            ],
        );
        row(
            facade,
            "moqui.call.CallLeg",
            &[
                ("callLegId", &leg),
                ("callSessionId", call_id),
                ("callParticipantId", &participant),
                ("statusId", "ClsAnswered"),
                ("legTypeEnumId", if user == AGENT_USER { "CltAgent" } else { "CltWeb" }),
            ],
        );
    }
    row(
        facade,
        "moqui.call.CallCaptions",
        &[
            ("callSessionId", call_id),
            ("captionsOn", "Y"),
            ("assistOn", "Y"),
            ("assistLegId", &format!("{call_id}-AG")),
        ],
    );
    room
}

/// What each leg says, as `hear#CallAssist` decides it now.
fn heard(facade: &EntityFacade, call_id: &str, user: &str, said: &str) -> Heard {
    decide(facade, call_id, &format!("{call_id}-{user}"), said, run::now_millis()).unwrap()
}

fn asked(heard: &Heard) -> Option<(&str, &str)> {
    match heard {
        Heard::Request(request) => Some((request.user.as_str(), request.text.as_str())),
        _ => None,
    }
}

/// D39: the host and a member the host switched on direct, each by their own assistant's name; a member not switched
/// on and a guest (even with the switch on) never; switching a member on makes them a director. The name alone is
/// answered, and the same leg's next words are the request.
#[test]
fn only_a_director_is_heard_and_only_by_their_assistants_name() {
    let bed = bed("directors");
    let _entered = bed.ctx.enter();
    install();
    call_with_assist(&bed.facade, "CA1");
    let facade = &bed.facade;
    assert_eq!(
        asked(&heard(facade, "CA1", "ann", "Assist, what is on today?")),
        Some(("ann", "what is on today?"))
    );
    assert_eq!(
        heard(facade, "CA1", "ann", "Pip, what is on today?"),
        Heard::Ignored("notAddressed"),
        "ann's assistant is Assist"
    );
    assert_eq!(
        heard(facade, "CA1", "ann", "We will ask Assist later."),
        Heard::Ignored("notAddressed")
    );
    assert_eq!(
        heard(facade, "CA1", "bob", "Assist, open the orders."),
        Heard::Ignored("notDirector"),
        "a member the host did not switch on"
    );
    assert_eq!(
        heard(facade, "CA1", "gus", "Assist, open the orders."),
        Heard::Ignored("notDirector"),
        "a guest never"
    );
    assert_eq!(
        heard(facade, "CA1", "carl", "Assist, open the orders."),
        Heard::Ignored("notAddressed"),
        "once carl has a name only it wakes his assistant"
    );
    assert_eq!(
        asked(&heard(facade, "CA1", "carl", "Hey Pip, open the orders.")),
        Some(("carl", "open the orders."))
    );
    assert_eq!(
        heard(facade, "CA1", "AG", "Assist, open the orders."),
        Heard::Ignored("notDirector")
    );
    // the host switches bob on
    set(
        facade,
        "moqui.call.CallParticipant",
        ("callParticipantId", "CA1-P-bob"),
        "assistDirector",
        "Y",
    );
    assert_eq!(
        asked(&heard(facade, "CA1", "bob", "Assist, open the orders.")),
        Some(("bob", "open the orders."))
    );
    // the name alone, then the request
    assert!(matches!(heard(facade, "CA1", "carl", "Pip."), Heard::Name(_)));
    assert_eq!(
        asked(&heard(facade, "CA1", "carl", "What is due this week?")),
        Some(("carl", "What is due this week?"))
    );
    assert_eq!(
        heard(facade, "CA1", "carl", "Thanks."),
        Heard::Ignored("notAddressed"),
        "only the next words"
    );
    // Assist not listening: nothing is heard
    set(
        facade,
        "moqui.call.CallCaptions",
        ("callSessionId", "CA1"),
        "assistOn",
        "N",
    );
    assert_eq!(
        heard(facade, "CA1", "ann", "Assist, what is on today?"),
        Heard::Ignored("notListening")
    );
}

/// The host's request runs as the host's own Assist on the chat surface in the call's room; its answer is said on the
/// call's Assist leg a sentence at a time, plain, and posted in the call's chat.
#[test]
fn a_directors_request_is_answered_aloud_and_in_the_chat() {
    let bed = bed("answer");
    let _entered = bed.ctx.enter();
    install();
    let room = call_with_assist(&bed.facade, "CA2");
    fake::script(
        &bed.endpoint,
        vec![fake::Reply::text("It is **ten** o'clock. Your stand-up is at noon.")],
    );
    login("ann");
    let parameters = BTreeMap::from([
        ("callSessionId".to_string(), Value::string("CA2")),
        ("callLegId".to_string(), Value::string("CA2-ann")),
        ("text".to_string(), Value::string("Assist, what time is it?")),
    ]);
    let out = hear_call_assist(&parameters, &bed.facade).unwrap();
    assert_eq!(field(&out, "heard"), "request");
    let run_id = field(&out, "runId");
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert!(observe::settle(&bed.factory, WAIT));
    let run = run::load_run(&bed.facade, &run_id).unwrap().unwrap();
    assert_eq!(
        (run.user_id.as_str(), run.agent_id.as_str(), run.surface),
        ("ann", "assist", Surface::Chat),
        "the director's own Assist"
    );
    let said = |done: bool| {
        let waited = Instant::now();
        loop {
            let said: Vec<String> = lock(&TEST_SAID)
                .iter()
                .filter(|(leg, _, _)| leg == "CA2-AG")
                .map(|(_, _, text)| text.clone())
                .collect();
            if done || said.len() >= 2 || waited.elapsed() > WAIT {
                return said;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    assert_eq!(
        said(false).join(" "),
        "It is ten o'clock. Your stand-up is at noon.",
        "said on the Assist leg, plain"
    );
    let reply = {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.chat.ChatEvent")
            .unwrap()
            .eq("chatRoomId", Value::string(&room))
            .eq("senderUserId", Value::string(AGENT_USER))
            .eq("eventTypeEnumId", Value::string("CetMessage"))
            .list()
            .unwrap()
            .values()
            .iter()
            .filter_map(|row| crate::text_of(row, "bodyText"))
            .collect::<Vec<_>>()
    };
    assert!(
        reply.iter().any(|text| text.contains("Your stand-up is at noon")),
        "the answer is in the call's chat: {reply:?}"
    );
    // a non-director's words start nothing and say nothing
    let before = said(true).len();
    let parameters = BTreeMap::from([
        ("callSessionId".to_string(), Value::string("CA2")),
        ("callLegId".to_string(), Value::string("CA2-bob")),
        ("text".to_string(), Value::string("Assist, what time is it?")),
    ]);
    let out = hear_call_assist(&parameters, &bed.facade).unwrap();
    assert_eq!(
        (field(&out, "heard"), field(&out, "reasonCode")),
        ("ignored".to_string(), "notDirector".to_string())
    );
    assert_eq!(said(true).len(), before);
}

/// The run's text is said once though it comes twice (live, then stored), whole sentences as they end, the rest at
/// the part's end, plain; a step that starts again drops what it had not said; an approval is pointed to, not asked.
#[test]
fn the_streamed_answer_is_said_once_a_sentence_at_a_time() {
    let mut voice = Voice::new("R1");
    let delta = |offset: u64, text: &str| json!({"messageId": "M1", "part": 0, "offset": offset, "text": text});
    let texts = |says: Vec<(String, String)>| says.into_iter().map(|(_, text)| text).collect::<Vec<_>>();
    assert!(voice.event("text.delta", &delta(0, "It is ten")).is_empty());
    assert_eq!(
        texts(voice.event("text.delta", &delta(9, " o'clock. Your meet"))),
        vec!["It is ten o'clock."]
    );
    // the stored chunk of what came live adds nothing
    assert!(voice
        .event("text.chunk", &delta(0, "It is ten o'clock. Your meet"))
        .is_empty());
    assert!(voice.event("text.delta", &delta(28, "ing is at")).is_empty());
    let done = voice.event("part.done", &json!({"messageId": "M1", "part": 0}));
    assert_eq!(done, vec![("R1-2".to_string(), "Your meeting is at".to_string())]);
    // a step that starts again: what it had not said is dropped
    assert!(voice
        .event(
            "text.delta",
            &json!({"messageId": "M2", "part": 0, "offset": 0, "text": "Let me"})
        )
        .is_empty());
    assert!(voice.event("step.restart", &json!({"messageId": "M2"})).is_empty());
    assert!(voice.event("run.done", &json!({})).is_empty());
    assert_eq!(
        texts(voice.event("approval.requested", &json!({"approvalId": "A1"}))),
        vec!["I have put it on your screen for you to decide."]
    );
    assert_eq!(
        spoken("## Today\n- **Standup** at `9:00`\n- See [the board](https://x.example/b) or https://y.example\n|a|b|\n|-|-|"),
        "Today Standup at 9:00 See the board or a link a b"
    );
}

/// With a live presenter the presenter's directors direct (a host, and the directors a host named), not the members
/// switched on in the people list; once it ends, those again. An agent's participant never directs, a host's role
/// notwithstanding, and a leg that left is not heard.
#[test]
fn the_presenters_directors_direct_while_it_is_live_and_never_an_agent() {
    let bed = bed("presenter");
    let _entered = bed.ctx.enter();
    install();
    call_with_assist(&bed.facade, "CA5");
    let facade = &bed.facade;
    row(
        facade,
        "moqui.agent.AgentPresenterSession",
        &[
            ("presenterSessionId", "CA5-PS"),
            ("callSessionId", "CA5"),
            ("statusId", "AgpnLive"),
        ],
    );
    row(
        facade,
        "moqui.agent.AgentPresenterDirector",
        &[("presenterSessionId", "CA5-PS"), ("userId", "bob"), ("fromDate", "0")],
    );
    row(
        facade,
        "moqui.agent.AgentPresenterDirector",
        &[
            ("presenterSessionId", "CA5-PS"),
            ("userId", "carl"),
            ("fromDate", "4102444800000"),
        ],
    );
    assert_eq!(
        asked(&heard(facade, "CA5", "bob", "Assist, next slide.")),
        Some(("bob", "next slide.")),
        "a director the host named"
    );
    assert_eq!(
        asked(&heard(facade, "CA5", "ann", "Assist, next slide.")),
        Some(("ann", "next slide.")),
        "a host"
    );
    assert_eq!(
        heard(facade, "CA5", "carl", "Pip, next slide."),
        Heard::Ignored("notDirector"),
        "a future presenter grant does not direct the call yet"
    );
    set(
        facade,
        "moqui.agent.AgentPresenterSession",
        ("presenterSessionId", "CA5-PS"),
        "statusId",
        "AgpnEnded",
    );
    assert_eq!(
        heard(facade, "CA5", "bob", "Assist, next slide."),
        Heard::Ignored("notDirector")
    );
    assert_eq!(
        asked(&heard(facade, "CA5", "carl", "Pip, next slide.")),
        Some(("carl", "next slide."))
    );
    // Assist's own participant, even as a host
    set(
        facade,
        "moqui.call.CallParticipant",
        ("callParticipantId", &format!("CA5-P-{AGENT_USER}")),
        "roleEnumId",
        "CprHost",
    );
    let (session, agent) = {
        let _authz = bed.ctx.disable_authz();
        (
            one(facade, "moqui.call.CallSession", "callSessionId", "CA5")
                .unwrap()
                .unwrap(),
            one(
                facade,
                "moqui.call.CallParticipant",
                "callParticipantId",
                &format!("CA5-P-{AGENT_USER}"),
            )
            .unwrap()
            .unwrap(),
        )
    };
    assert!(!directs(facade, &session, &agent).unwrap());
    assert_eq!(
        heard(facade, "CA5", "AG", "Assist, next slide."),
        Heard::Ignored("notDirector")
    );
    // a leg that left
    set(
        facade,
        "moqui.call.CallLeg",
        ("callLegId", "CA5-ann"),
        "statusId",
        "ClsLeft",
    );
    assert_eq!(
        heard(facade, "CA5", "ann", "Assist, next slide."),
        Heard::Ignored("notListening")
    );
}

/// As the edge link's user, a leg is heard only when it is held on the edge node: its own media node, else the call's,
/// must be the edge node's (edgeLinked).
#[test]
fn the_edge_link_hears_only_a_leg_held_on_its_edge_node() {
    let bed = bed("edge");
    let _entered = bed.ctx.enter();
    install();
    call_with_assist(&bed.facade, "CA6");
    let facade = &bed.facade;
    row(
        facade,
        "moqui.security.UserAccount",
        &[("userId", "_EDGE_"), ("username", "_edge_")],
    );
    row(
        facade,
        "moqui.call.CallMediaNode",
        &[("instanceId", "CA6-EDGE"), ("edgeLinked", "Y")],
    );
    row(
        facade,
        "moqui.call.CallMediaNode",
        &[("instanceId", "CA6-LOCAL"), ("edgeLinked", "N")],
    );
    {
        let _authz = bed.ctx.disable_authz();
        moqui_core::user::internal_login_user("_edge_").unwrap();
    }
    let decided = || decide(facade, "CA6", "CA6-ann", "Assist, what is on today?", run::now_millis());
    assert!(decided().is_err(), "the call's media is on no edge node");
    set(
        facade,
        "moqui.call.CallSession",
        ("callSessionId", "CA6"),
        "mediaNodeId",
        "CA6-EDGE",
    );
    assert_eq!(
        asked(&decided().unwrap()),
        Some(("ann", "what is on today?")),
        "the call's media on the edge node"
    );
    set(
        facade,
        "moqui.call.CallLeg",
        ("callLegId", "CA6-ann"),
        "mediaNodeId",
        "CA6-LOCAL",
    );
    assert!(decided().is_err(), "the leg is held on another node");
    // anyone else is not asked about nodes
    login("ann");
    assert_eq!(asked(&decided().unwrap()), Some(("ann", "what is on today?")));
}

/// In a call whose room has a member from outside, the director's request is still answered aloud (everyone in the
/// call hears it, D39 audience), but nothing is posted in the room: the run's conversation is not tied to it.
#[test]
fn a_room_with_an_outside_member_hears_the_answer_but_gets_no_post() {
    let bed = bed("outside");
    let _entered = bed.ctx.enter();
    install();
    let room = call_with_assist(&bed.facade, "CA7");
    row(
        &bed.facade,
        "moqui.chat.ChatRoomMember",
        &[
            ("chatRoomId", &room),
            ("chatActorId", "CA7-EXT"),
            ("roleEnumId", "CmrMember"),
        ],
    );
    fake::script(&bed.endpoint, vec![fake::Reply::text("It is ten o'clock.")]);
    login("ann");
    let parameters = BTreeMap::from([
        ("callSessionId".to_string(), Value::string("CA7")),
        ("callLegId".to_string(), Value::string("CA7-ann")),
        ("text".to_string(), Value::string("Assist, what time is it?")),
    ]);
    let out = hear_call_assist(&parameters, &bed.facade).unwrap();
    assert_eq!(field(&out, "heard"), "request");
    let run_id = field(&out, "runId");
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert!(observe::settle(&bed.factory, WAIT));
    let waited = Instant::now();
    while !lock(&TEST_SAID).iter().any(|(leg, _, _)| leg == "CA7-AG") && waited.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(20));
    }
    let said: Vec<String> = lock(&TEST_SAID)
        .iter()
        .filter(|(leg, _, _)| leg == "CA7-AG")
        .map(|(_, _, text)| text.clone())
        .collect();
    assert_eq!(said, vec!["It is ten o'clock.".to_string()], "said aloud");
    let _authz = bed.ctx.disable_authz();
    let posted = bed
        .facade
        .find("moqui.chat.ChatEvent")
        .unwrap()
        .eq("chatRoomId", Value::string(&room))
        .eq("senderUserId", Value::string(AGENT_USER))
        .eq("eventTypeEnumId", Value::string("CetMessage"))
        .count()
        .unwrap();
    assert_eq!(posted, 0, "not posted in the room");
    let run = run::load_run(&bed.facade, &run_id).unwrap().unwrap();
    let conversation = one(&bed.facade, run::CONVERSATION, "conversationId", &run.conversation_id)
        .unwrap()
        .unwrap();
    assert_eq!(text(&conversation, "chatRoomId"), "", "the director's own conversation");
}

/// One run speaks on an agent leg at a time: a second run's lines wait until the first is done, or until it waits on
/// its director with nothing left to say; a run done with lines left says them first.
#[test]
fn one_run_speaks_at_a_time_on_a_leg() {
    let line = |n: &str| (n.to_string(), n.to_string());
    let mut floor = Floor::default();
    floor.enter("A");
    floor.enter("B");
    floor.line("B", "B-1".to_string(), "B-1".to_string());
    assert_eq!(floor.next(), None, "B waits for A");
    floor.line("A", "A-1".to_string(), "A-1".to_string());
    floor.line("B", "B-2".to_string(), "B-2".to_string());
    floor.line("A", "A-2".to_string(), "A-2".to_string());
    assert_eq!(floor.next(), Some(line("A-1")));
    assert_eq!(floor.next(), Some(line("A-2")));
    assert_eq!(floor.next(), None, "A has more to say");
    // A waits on an approval: its last line, then B
    floor.line("A", "A-3".to_string(), "A-3".to_string());
    floor.wait("A");
    assert_eq!(floor.next(), Some(line("A-3")));
    assert_eq!(floor.next(), Some(line("B-1")));
    assert_eq!(floor.next(), Some(line("B-2")));
    // A goes on after its approval, behind B
    floor.line("A", "A-4".to_string(), "A-4".to_string());
    assert_eq!(floor.next(), None, "B's turn until it is done");
    floor.leave("B");
    assert_eq!(floor.next(), Some(line("A-4")));
    floor.leave("A");
    assert_eq!(floor.next(), None);
    assert!(floor.is_empty());

    // the leg's sayer: two runs' lines given at once are said run by run
    let bed = bed("floor");
    let _entered = bed.ctx.enter();
    floor_enter(&bed.factory, "FL-AG", "R1");
    floor_enter(&bed.factory, "FL-AG", "R2");
    for n in 1..=3 {
        on_floor("FL-AG", |floor| {
            floor.line("R2", format!("R2-{n}"), format!("two {n}"));
            floor.line("R1", format!("R1-{n}"), format!("one {n}"));
        });
    }
    floor_leave("FL-AG", "R2");
    floor_leave("FL-AG", "R1");
    let waited = Instant::now();
    let said = loop {
        let said: Vec<String> = lock(&TEST_SAID)
            .iter()
            .filter(|(leg, _, _)| leg == "FL-AG")
            .map(|(_, _, text)| text.clone())
            .collect();
        if said.len() >= 6 || waited.elapsed() > WAIT {
            break said;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(said, vec!["one 1", "one 2", "one 3", "two 1", "two 2", "two 3"]);
    let waited = Instant::now();
    while lock(&floors().0).contains_key("FL-AG") && waited.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !lock(&floors().0).contains_key("FL-AG"),
        "the sayer ends with the last turn"
    );
}

/// "Yes?" to the name alone takes its turn on the leg's floor: said first when no answer is being said (before a run
/// that has not begun, or while the run waits on its director), and skipped while an answer is in the middle of its
/// sentences, so it never comes between them.
#[test]
fn yes_never_comes_between_an_answers_sentences() {
    let line = |n: &str| Some((n.to_string(), n.to_string()));
    let reply = |floor: &mut Floor, n: &str| floor.reply(n.to_string(), n.to_string());
    let mut floor = Floor::default();
    assert!(reply(&mut floor, "Y1"), "nothing is being said");
    assert_eq!(floor.next(), line("Y1"));
    assert_eq!(floor.next(), None);
    assert!(floor.is_empty());
    // a run whose answer has not begun: "Yes?" goes first
    floor.enter("A");
    floor.line("A", "A-1".to_string(), "A-1".to_string());
    assert!(reply(&mut floor, "Y2"));
    assert_eq!(floor.next(), line("Y2"));
    assert_eq!(floor.next(), line("A-1"));
    // A has begun and has more to say (a line waiting, or more to come): skipped
    assert!(!reply(&mut floor, "Y3"), "the model is still writing A's answer");
    floor.line("A", "A-2".to_string(), "A-2".to_string());
    assert!(!reply(&mut floor, "Y4"), "A's next sentence waits");
    assert_eq!(floor.next(), line("A-2"));
    // A waits on its director with nothing left to say: the leg is quiet, "Yes?" is said
    floor.wait("A");
    assert!(reply(&mut floor, "Y5"));
    assert_eq!(floor.next(), line("Y5"));
    // A done with a line left is still speaking; once said, "Yes?" may come
    floor.line("A", "A-3".to_string(), "A-3".to_string());
    floor.leave("A");
    assert!(!reply(&mut floor, "Y6"));
    assert_eq!(floor.next(), line("A-3"));
    assert_eq!(floor.next(), None);
    assert!(floor.is_empty());
    assert!(reply(&mut floor, "Y7"));

    // on a leg with no floor its sayer says it and ends
    let bed = bed("yes");
    let _entered = bed.ctx.enter();
    assert!(super::reply(&bed.factory, "YS-AG", "1-name"));
    let waited = Instant::now();
    while !lock(&TEST_SAID).iter().any(|(leg, _, _)| leg == "YS-AG") && waited.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(10));
    }
    let said: Vec<(String, String)> = lock(&TEST_SAID)
        .iter()
        .filter(|(leg, _, _)| leg == "YS-AG")
        .map(|(_, id, text)| (id.clone(), text.clone()))
        .collect();
    assert_eq!(said, vec![("1-name".to_string(), "Yes?".to_string())]);
}

/// The "Yes?" window is a row: the name alone heard by one `hear#CallAssist` call, the words after it by another that
/// holds nothing of the first (a member that took the call's hearing over), are the request; each leg has its own
/// window; past ten seconds the words are not taken.
#[test]
fn the_name_alone_holds_on_any_node_for_ten_seconds() {
    let bed = bed("window");
    let _entered = bed.ctx.enter();
    install();
    call_with_assist(&bed.facade, "CA8");
    let facade = &bed.facade;
    let parameters = |leg: &str, said: &str| {
        BTreeMap::from([
            ("callSessionId".to_string(), Value::string("CA8")),
            ("callLegId".to_string(), Value::string(leg)),
            ("text".to_string(), Value::string(said)),
        ])
    };
    let out = hear_call_assist(&parameters("CA8-carl", "Pip."), facade).unwrap();
    assert_eq!(field(&out, "heard"), "name");
    let windows = || {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade
            .find("moqui.call.CallAssistNamed")
            .unwrap()
            .eq("callSessionId", Value::string("CA8"))
            .list()
            .unwrap()
            .values()
            .iter()
            .map(|row| text(row, "callLegId"))
            .collect::<Vec<_>>()
    };
    assert_eq!(windows(), vec!["CA8-carl".to_string()], "kept as a row");
    let waited = Instant::now();
    while !lock(&TEST_SAID).iter().any(|(leg, _, _)| leg == "CA8-AG") && waited.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(lock(&TEST_SAID)
        .iter()
        .any(|(leg, _, said)| leg == "CA8-AG" && said == "Yes?"));
    // ann says the name alone too: each leg has its own window
    let now = run::now_millis();
    assert!(matches!(
        decide(facade, "CA8", "CA8-ann", "Assist.", now).unwrap(),
        Heard::Name(_)
    ));
    // the next words, decided by a call that holds nothing of the first
    assert_eq!(
        asked(&decide(facade, "CA8", "CA8-carl", "What is due this week?", now + 2_000).unwrap()),
        Some(("carl", "What is due this week?"))
    );
    assert_eq!(
        asked(&decide(facade, "CA8", "CA8-ann", "Open the orders.", now + 3_000).unwrap()),
        Some(("ann", "Open the orders."))
    );
    assert!(windows().is_empty(), "a window is taken once");
    // past ten seconds the words are not the request, and the window is gone
    assert!(matches!(
        decide(facade, "CA8", "CA8-carl", "Pip!", now).unwrap(),
        Heard::Name(_)
    ));
    assert_eq!(
        decide(facade, "CA8", "CA8-carl", "What is due this week?", now + 11_000).unwrap(),
        Heard::Ignored("notAddressed")
    );
    assert!(windows().is_empty());
}

/// One member hears a call while Assist listens: the first hearing takes it (`CallCaptions.assistNodeId`), another
/// member given what a leg said sends it there while that one is live, and takes the call over when it is not; with
/// Assist off no member takes it. What is sent on is heard by the member it reaches, not sent on again.
#[test]
fn one_member_hears_a_call_and_another_sends_on_to_it() {
    let bed = bed("route");
    let _entered = bed.ctx.enter();
    install();
    call_with_assist(&bed.facade, "CA9");
    let facade = &bed.facade;
    let node = || {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        text(
            &facade
                .find("moqui.call.CallCaptions")
                .unwrap()
                .eq("callSessionId", Value::string("CA9"))
                .one()
                .unwrap()
                .unwrap(),
            "assistNodeId",
        )
    };
    let route_as = |own: &str, live: &[&str]| route(facade, "CA9", own, |node| live.contains(&node)).unwrap();
    assert_eq!(route_as("A", &["A", "B"]), None, "the first hearing takes the call");
    assert_eq!(node(), "A");
    assert_eq!(route_as("A", &["A", "B"]), None);
    assert_eq!(
        route_as("B", &["A", "B"]),
        Some("A".to_string()),
        "sent to the member that hears it"
    );
    assert_eq!(node(), "A");
    assert_eq!(route_as("B", &["B"]), None, "A is not live: B takes the call over");
    assert_eq!(node(), "B");
    assert_eq!(route_as("A", &["A", "B"]), Some("B".to_string()));
    // Assist off: nothing to hear, no one takes it
    set(
        facade,
        "moqui.call.CallCaptions",
        ("callSessionId", "CA9"),
        "assistNodeId",
        "",
    );
    set(
        facade,
        "moqui.call.CallCaptions",
        ("callSessionId", "CA9"),
        "assistOn",
        "N",
    );
    assert_eq!(route_as("A", &["A"]), None);
    assert_eq!(node(), "");
    assert_eq!(route(facade, "NO-CALL", "A", |_| true).unwrap(), None);
    set(
        facade,
        "moqui.call.CallCaptions",
        ("callSessionId", "CA9"),
        "assistOn",
        "Y",
    );

    // what another member sent on is heard here: carl's name alone opens his window, as a hearing here does
    let body = forward_body("this-member", "CA9", "CA9-carl", "Pip.", "");
    assert_eq!(body["target"], "this-member");
    receive(&bed.factory, &body);
    let window = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade
            .find("moqui.call.CallAssistNamed")
            .unwrap()
            .eq("callSessionId", Value::string("CA9"))
            .eq("callLegId", Value::string("CA9-carl"))
            .count()
            .unwrap()
    };
    assert_eq!(window, 1, "heard by the member it reached");
    assert_eq!(
        node(),
        "",
        "a forwarded hearing takes nothing (this test's member is in no cluster)"
    );
}

/// A window is never an error for the words after it: one another hearing deleted first (a concurrent take) counts as
/// none, as does one past its time; only the hearing whose delete removed the row has the request. The name alone
/// again moves the leg's window on, rather than deleting and making it again.
#[test]
fn a_window_taken_elsewhere_or_not_deleted_counts_as_none() {
    let bed = bed("take");
    let _entered = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    let facade = &bed.facade;
    let now = run::now_millis();
    named_open(facade, "CT1", "CT1-carl", now).unwrap();
    named_open(facade, "CT1", "CT1-carl", now + 1_000).unwrap();
    let read = || {
        facade
            .find("moqui.call.CallAssistNamed")
            .unwrap()
            .eq("callSessionId", Value::string("CT1"))
            .eq("callLegId", Value::string("CT1-carl"))
            .one()
            .unwrap()
    };
    let stale = read().expect("the window");
    assert_eq!(
        stale.get("untilDate").and_then(crate::millis_of),
        Some(now + 11_000),
        "moved on"
    );
    // another hearing takes it first: this one's delete removes nothing
    assert!(named_take(facade, "CT1", "CT1-carl", now + 2_000));
    assert!(!take_row(facade, &stale, now + 2_000), "taken elsewhere");
    assert!(!named_take(facade, "CT1", "CT1-carl", now + 2_000), "gone");
    // past its time: none, and deleted
    named_open(facade, "CT1", "CT1-carl", now).unwrap();
    assert!(!named_take(facade, "CT1", "CT1-carl", now + 10_000));
    assert!(read().is_none());
    // a past window of another leg goes when a name alone is heard; one still open stays
    named_open(facade, "CT1", "CT1-ann", now).unwrap();
    named_open(facade, "CT1", "CT1-bob", now + 5_000).unwrap();
    named_open(facade, "CT1", "CT1-carl", now + 12_000).unwrap();
    let legs: Vec<String> = facade
        .find("moqui.call.CallAssistNamed")
        .unwrap()
        .eq("callSessionId", Value::string("CT1"))
        .order_by("callLegId", false)
        .list()
        .unwrap()
        .values()
        .iter()
        .map(|row| text(row, "callLegId"))
        .collect();
    assert_eq!(legs, vec!["CT1-bob".to_string(), "CT1-carl".to_string()]);
}
