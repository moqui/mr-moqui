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

//! Assist in calls (plans/Machine-Learning.md §2.8) on the scripted fake provider and the in-memory database: a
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

struct Bed {
    ctx: ExecutionContext,
    factory: Arc<ExecutionContextFactory>,
    facade: EntityFacade,
    endpoint: String,
}

fn bed(name: &str) -> Bed {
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
fn install() {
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

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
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

fn set(facade: &EntityFacade, entity: &str, key: (&str, &str), field: &str, to: &str) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    facade
        .find(entity)
        .unwrap()
        .eq(key.0, Value::string(key.1))
        .update_all([(field.to_string(), Value::string(to))])
        .unwrap();
}

fn login(user_id: &str) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    moqui_core::user::internal_login_user(user_id).unwrap();
}

fn call(name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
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

fn field(out: &BTreeMap<String, Value>, key: &str) -> String {
    out.get(key).map(to_plain_string).unwrap_or_default()
}

/// Users with AgentUse; Assist's chat user and agent; a room of ann, bob, carl and Assist; call `call` in it with ann
/// its host, bob and carl members, gus a guest (switched on, as a row could be), each on a leg `<call>-<user>`, and
/// the Assist leg `<call>-AG`; Assist listening. Carl calls his assistant Pip. Out: the room.
fn call_with_assist(facade: &EntityFacade, call_id: &str) -> String {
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
    decide(facade, call_id, &format!("{call_id}-{user}"), said, Instant::now()).unwrap()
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
