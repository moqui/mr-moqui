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

//! The watch tool against the scripted provider on the in-memory database: a record watched with the permission, what its agent
//! is told and is not, a wait, and a turn that a change starts. Pages and screens are in moqui-host's
//! `tests/it/agent_watch.rs`.

use std::sync::Arc;
use std::time::Duration;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::{of_conversation, WatchRow, WATCH, WATCH_ALL};
use crate::provider::fake::{self, Reply, Step};
use crate::run::test_support::{grant, grant_agent_use};
use crate::run::{
    load_run, quietly, start_run, wait_for, RunState, StartRequest, Started, CONVERSATION, MESSAGE, PART, RUN,
};
use crate::text_of;
use crate::tools::{watch, PauseKind, ToolOutcome};

const USER: &str = "watch.tester";
const OTHER: &str = "watch.other";
const EMAIL: &str = "moqui.basic.email.EmailMessage";
const WAIT: Duration = Duration::from_secs(15);

struct Bed {
    ctx: ExecutionContext,
    factory: Arc<ExecutionContextFactory>,
    facade: EntityFacade,
    endpoint: String,
}

fn bed(name: &str, watch: &str) -> Bed {
    let endpoint = format!("watch-{name}");
    let conf = format!(
        r#"<moqui-conf><llm-facade>
            <endpoint id="{endpoint}" protocol="fake"/>
            <model id="{endpoint}" endpoint="{endpoint}" name="fake-1" context-window="32768"/>
            <bind feature="assist" model="{endpoint}" reasoning="none"/>
            <agent-watch enabled="true" quiet-seconds="0" longest-quiet-seconds="0" {watch}/>
        </llm-facade></moqui-conf>"#
    );
    let ctx = ExecutionContextFactory::test_context_in(
        &conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let locked = [
        ("agent_run", "agent_run_id"),
        ("agent_conversation", "conversation_id"),
        ("agent_watch", "agent_watch_id"),
    ];
    let facade = moqui_core::testing::open_with_row_locks(&locked, 1000);
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    fake::clear(&endpoint);
    for (id, name) in [(USER, "Watch Tester"), (OTHER, "Other Person")] {
        create(
            &facade,
            "moqui.security.UserAccount",
            &[("userId", id), ("username", id), ("userFullName", name)],
        );
        grant_agent_use(&facade, id);
    }
    create(
        &facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "assist"),
            ("agentName", "assist"),
            ("featureId", "assist"),
            ("surfaces", "drawer"),
        ],
    );
    create(
        &facade,
        "moqui.agent.AgentToolPolicy",
        &[
            ("agentToolPolicyId", "W1"),
            ("agentId", "assist"),
            ("toolPattern", "watch"),
        ],
    );
    create(&facade, EMAIL, &[("emailMessageId", "E1"), ("subject", "First")]);
    super::keeper::start(ctx.factory());
    Bed {
        factory: Arc::clone(ctx.factory()),
        ctx,
        facade,
        endpoint,
    }
}

fn create(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (field, text) in fields {
        value.set(*field, Value::string(*text));
    }
    value.create(facade).unwrap();
}

/// Change the watched record as `user`.
fn change(bed: &Bed, user: &str, subject: &str) {
    moqui_core::user::as_user(user, || {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let mut row = bed.facade.make_value(EMAIL).unwrap();
        row.set("emailMessageId", Value::string("E1"));
        row.set("subject", Value::string(subject));
        row.update(&bed.facade).unwrap();
    })
    .unwrap();
}

/// Change the watched record as the agent of the run `run_id`.
fn own_change(bed: &Bed, run_id: &str, subject: &str) {
    let own = moqui_core::context::AgentOrigin {
        agent_id: "assist".to_string(),
        run_id: Some(run_id.to_string()),
        withheld: None,
        floor_scope: None,
        mesh_session: None,
    };
    moqui_core::user::as_user(USER, || {
        ExecutionContext::with_current(|ec| ec.set_agent_origin(Some(own)));
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        let mut row = bed.facade.make_value(EMAIL).unwrap();
        row.set("emailMessageId", Value::string("E1"));
        row.set("subject", Value::string(subject));
        row.update(&bed.facade).unwrap();
    })
    .unwrap();
}

fn calls(id: &str, arguments: Json) -> Reply {
    Reply::steps(vec![
        Step::Tool {
            id: id.to_string(),
            name: "watch".to_string(),
            arguments: arguments.to_string(),
            pieces: 1,
        },
        Step::Finish("tool_calls".to_string()),
    ])
}

fn turn(bed: &Bed, text: &str, conversation_id: Option<&str>) -> Started {
    let request = StartRequest {
        user_id: USER.to_string(),
        text: text.to_string(),
        conversation_id: conversation_id.map(str::to_string),
        ..StartRequest::default()
    };
    start_run(&bed.factory, &request).unwrap()
}

fn ended(bed: &Bed, started: &Started) -> RunState {
    wait_for(&bed.factory, &started.run_id, WAIT).unwrap()
}

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + WAIT;
    while !done() {
        assert!(std::time::Instant::now() < deadline, "not in time: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn watches(bed: &Bed, conversation_id: &str) -> Vec<WatchRow> {
    quietly(|| of_conversation(&bed.facade, conversation_id)).unwrap()
}

/// A field of the one watch there is, as it is kept.
fn stored(bed: &Bed, field: &str) -> String {
    let rows = quietly(|| bed.facade.find(WATCH).unwrap().list()).unwrap();
    text_of(&rows.values()[0], field).unwrap_or_default()
}

/// The texts of a conversation's messages of `role`, in order.
fn texts(bed: &Bed, conversation_id: &str, role: &str) -> Vec<String> {
    let messages = bed
        .facade
        .find(MESSAGE)
        .unwrap()
        .eq("conversationId", Value::string(conversation_id))
        .eq("role", Value::string(role))
        .order_by("messageSeq", false)
        .list()
        .unwrap();
    let text = |message: &moqui_core::entity::EntityValue| {
        let parts = bed
            .facade
            .find(PART)
            .unwrap()
            .eq(
                "agentMessageId",
                Value::string(text_of(message, "agentMessageId").unwrap()),
            )
            .list()
            .unwrap();
        parts
            .values()
            .iter()
            .filter_map(|part| text_of(part, "textValue"))
            .collect::<String>()
    };
    messages.values().iter().map(text).collect()
}

fn runs(bed: &Bed, conversation_id: &str) -> usize {
    let rows = bed
        .facade
        .find(RUN)
        .unwrap()
        .eq("conversationId", Value::string(conversation_id))
        .list()
        .unwrap();
    rows.values().len()
}

#[test]
fn a_record_is_watched_with_the_permission_and_the_agent_told_who_changed_it_and_what() {
    let bed = bed("record", "");
    let _entered = bed.ctx.enter();
    let start = json!({"action": "start", "entity": EMAIL, "id": "E1"});
    // without the permission, and for one that no generic tool shows
    fake::script(&bed.endpoint, vec![calls("c1", start.clone()), Reply::text("No.")]);
    let refused = turn(&bed, "Watch it", None);
    assert_eq!(ended(&bed, &refused), RunState::Completed);
    let told = texts(&bed, &refused.conversation_id, "tool");
    assert!(
        told[0].contains(WATCH_ALL) && told[0].contains("on a screen that shows it"),
        "{told:?}"
    );
    grant(&bed.facade, USER, WATCH_ALL);
    let account = json!({"action": "start", "entity": "moqui.security.UserGroupPermission", "id": "X"});
    fake::script(
        &bed.endpoint,
        vec![
            calls("c1", account),
            calls("c2", start.clone()),
            calls("c3", start),
            Reply::text("Watched."),
        ],
    );
    let watched = turn(&bed, "Watch it", None);
    assert_eq!(ended(&bed, &watched), RunState::Completed);
    let told = texts(&bed, &watched.conversation_id, "tool");
    assert!(
        told[0].contains("not_watched") && told[1].contains("is watched as"),
        "{told:?}"
    );
    assert!(told[2].contains("still watched"), "{told:?}");
    let conversation = watched.conversation_id.as_str();
    assert_eq!(watches(&bed, conversation).len(), 1);

    // another's change is told before the next step, with the field's name and no value
    until("it stands", || bed.facade.watches().any_standing());
    change(&bed, OTHER, "Secret plan");
    until("the change is kept", || watches(&bed, conversation)[0].has_news());
    let kept = stored(&bed, "changesJson") + &stored(&bed, "markText");
    assert!(
        kept.contains(OTHER) && kept.contains("subject") && !kept.contains("Secret"),
        "{kept}"
    );
    // the conversation is not started by itself: nobody asked for that
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(runs(&bed, conversation), 1);
    fake::script(&bed.endpoint, vec![Reply::text("I see.")]);
    let next = turn(&bed, "And now?", Some(conversation));
    assert_eq!(ended(&bed, &next), RunState::Completed);
    let notes = texts(&bed, conversation, "system");
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("<untrusted from=\"watch\">") && notes[0].contains("Fields: subject"),
        "{notes:?}"
    );
    assert!(
        notes[0].contains("EmailMessage E1: changed by") && !notes[0].contains("Secret"),
        "{notes:?}"
    );
    let sent = fake::requests(&bed.endpoint).pop().unwrap()["messages"].to_string();
    assert!(sent.contains("Fields: subject"), "{sent}");
    assert!(!watches(&bed, conversation)[0].has_news());

    // a change that comes to nothing is none
    change(&bed, OTHER, "Secret plan");
    // and when the user may not see it any more the watch ends, which is told once
    std::thread::sleep(Duration::from_millis(300));
    assert!(!watches(&bed, conversation)[0].has_news());
    quietly(|| {
        bed.facade
            .find("moqui.security.UserGroupPermission")
            .unwrap()
            .eq("userPermissionId", Value::string(WATCH_ALL))
            .delete_all()
    })
    .unwrap();
    change(&bed, OTHER, "Third");
    until("it ended", || {
        watches(&bed, conversation).iter().all(|watch| watch.ended.is_some())
    });
    fake::script(&bed.endpoint, vec![Reply::text("Over.")]);
    ended(&bed, &turn(&bed, "Still?", Some(conversation)));
    let notes = texts(&bed, conversation, "system");
    assert!(notes.len() == 2 && notes[1].contains("it ended"), "{notes:?}");
    assert!(watches(&bed, conversation).is_empty() && !bed.facade.watches().any_standing());
}

#[test]
fn a_wait_ends_with_a_change_by_another_and_not_with_the_agents_own() {
    let bed = bed("wait", "");
    let _entered = bed.ctx.enter();
    grant(&bed.facade, USER, WATCH_ALL);
    let start = json!({"action": "start", "entity": EMAIL, "id": "E1"});
    let wait = json!({"action": "wait"});
    fake::script(
        &bed.endpoint,
        vec![calls("c1", start), calls("c2", wait), Reply::text("Done.")],
    );
    let started = turn(&bed, "Follow it", None);
    let run = || load_run(&bed.facade, &started.run_id).unwrap().unwrap();
    until("it waits", || run().pause_kind == Some(PauseKind::Watch));

    let mark = || stored(&bed, "markText");
    let before = mark();
    own_change(&bed, &started.run_id, "Its own");
    until("its own change is looked into", || mark() != before);
    assert_eq!(run().pause_kind, Some(PauseKind::Watch));

    // someone else's while its own is looked into is told all the same
    let seq = || watches(&bed, &started.conversation_id)[0].change_seq;
    assert_eq!(seq(), 0);
    // the user's by hand is another's
    change(&bed, USER, "By hand");
    until("it went on", || run().state.is_terminal());
    assert_eq!(run().state, RunState::Completed);
    let told = texts(&bed, &started.conversation_id, "tool");
    assert!(told[1].contains("Something you watch changed"), "{told:?}");
    assert_eq!(texts(&bed, &started.conversation_id, "system").len(), 1);
    for n in 0..10 {
        let before = seq();
        own_change(&bed, &started.run_id, &format!("Own {n}"));
        change(&bed, OTHER, &format!("Theirs {n}"));
        until("it is kept", || seq() > before);
    }
}

#[test]
fn a_wait_ends_when_what_is_watched_is_stopped_by_its_user_or_the_tool_turned_off() {
    let bed = bed("stopped", "");
    let _entered = bed.ctx.enter();
    grant(&bed.facade, USER, WATCH_ALL);
    let start = json!({"action": "start", "entity": EMAIL, "id": "E1"});
    let replies = || {
        vec![
            calls("c1", start.clone()),
            calls("c2", json!({"action": "wait"})),
            Reply::text("Done."),
        ]
    };
    let waiting = |started: &Started| {
        until("it waits", || {
            load_run(&bed.facade, &started.run_id).unwrap().unwrap().pause_kind == Some(PauseKind::Watch)
        });
    };
    fake::script(&bed.endpoint, replies());
    let started = turn(&bed, "Follow it", None);
    waiting(&started);
    let watch_id = watches(&bed, &started.conversation_id)[0].watch_id.clone();
    drawer(USER, "stopWatch", json!({"watchId": watch_id})).unwrap();
    until("it went on", || {
        load_run(&bed.facade, &started.run_id).unwrap().unwrap().state == RunState::Completed
    });
    let told = texts(&bed, &started.conversation_id, "tool");
    assert!(told[1].contains("not watched any more"), "{told:?}");

    fake::script(&bed.endpoint, replies());
    let started = turn(&bed, "Follow it", None);
    waiting(&started);
    create(
        &bed.facade,
        moqui_core::user::withhold::WITHHOLD_ENTITY,
        &[
            ("withholdId", "W1"),
            ("userId", USER),
            ("withholdTypeEnumId", moqui_core::user::withhold::AWT_TOOL),
            ("withheldId", super::TOOL),
        ],
    );
    change(&bed, OTHER, "Not told");
    until("the watch ended", || !stored(&bed, "endedDate").is_empty());
}

#[test]
fn a_change_starts_a_turn_where_the_watch_asks_for_it() {
    let bed = bed("wake", r#"wakes-unattended="2""#);
    let _entered = bed.ctx.enter();
    grant(&bed.facade, USER, WATCH_ALL);
    let start = json!({"action": "start", "entity": EMAIL, "id": "E1", "wake": true});
    fake::script(
        &bed.endpoint,
        vec![
            calls("c1", start),
            Reply::text("Watched."),
            Reply::text("Once."),
            Reply::text("Twice."),
        ],
    );
    let started = turn(&bed, "Tell me when it changes", None);
    assert_eq!(ended(&bed, &started), RunState::Completed);
    let conversation = started.conversation_id.as_str();
    let answers = || texts(&bed, conversation, "assistant");
    // the last of the runs the user may have at once is theirs
    for id in ["R1", "R2", "R3"] {
        let fields = [
            ("agentRunId", id),
            ("userId", USER),
            ("statusId", RunState::Working.status_id()),
        ];
        create(&bed.facade, RUN, &fields);
    }
    change(&bed, OTHER, "Second");
    until("it is kept", || watches(&bed, conversation)[0].has_news());
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(runs(&bed, conversation), 1);
    let theirs = vec![Value::string("R1"), Value::string("R2"), Value::string("R3")];
    let find = bed.facade.find(RUN).unwrap();
    find.condition(moqui_db::sql::Condition::is_in("agentRunId", theirs))
        .delete_all()
        .unwrap();
    until("a turn", || answers().last().is_some_and(|text| text == "Once."));
    let notes = texts(&bed, conversation, "system");
    assert!(
        notes[0].contains("Fields: subject") && notes[0].contains("the user wrote nothing"),
        "{notes:?}"
    );
    // the change is the turn's message for the model, and none of the user's
    let sent = fake::requests(&bed.endpoint).pop().unwrap()["messages"].clone();
    assert_eq!(sent.as_array().unwrap().last().unwrap()["role"], "user");
    assert_eq!(texts(&bed, conversation, "user").len(), 1);
    change(&bed, OTHER, "Third");
    until("another", || answers().last().is_some_and(|text| text == "Twice."));

    // it is known as begun by a change: to the clients, and to the model that judges what it does
    let shown = drawer(USER, "conversation", json!({"conversationId": conversation})).unwrap();
    let woken: Vec<bool> = shown["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|run| run["woken"] == json!(true))
        .collect();
    assert_eq!(woken, [false, true, true]);
    let last = shown["runs"][2]["runId"].as_str().unwrap();
    let run = load_run(&bed.facade, last).unwrap().unwrap();
    let judged = quietly(|| crate::approval::auto::shown::messages(&bed.facade, &run, &[], &[])).unwrap();
    assert!(
        judged.last().unwrap()["note"]
            .as_str()
            .unwrap()
            .contains("started by a change"),
        "{judged:?}"
    );
    let again = json!({"conversationId": conversation, "clientMessageId": "m1", "clientId": "t1"});
    assert_eq!(drawer(USER, "retry", again).unwrap_err().status, 409);

    // two in a row with nothing from the user: the next waits for them
    change(&bed, OTHER, "Fourth");
    until("it is kept", || watches(&bed, conversation)[0].has_news());
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(runs(&bed, conversation), 3);
    // of which their inbox says so
    let watch = &watches(&bed, conversation)[0];
    assert_eq!(watch.inbox_seq, watch.change_seq);
}

/// An agent that asks for a turn at a change is told that there will be none where no turn is ever begun: in a private
/// conversation, one of a chat or a job, one of another agent's worker, and with the setting off. The list says the same.
#[test]
fn a_watch_promises_a_turn_only_where_a_change_may_start_one() {
    let bed = bed("promise", "");
    let _entered = bed.ctx.enter();
    grant(&bed.facade, USER, WATCH_ALL);
    let begun = |id: &str| {
        let start = json!({"action": "start", "entity": EMAIL, "id": "E1", "wake": true});
        fake::script(&bed.endpoint, vec![calls(id, start), Reply::text("Watched.")]);
    };
    let answered = |conversation_id: &str| texts(&bed, conversation_id, "tool").pop().unwrap_or_default();
    begun("c1");
    let started = turn(&bed, "Tell me when it changes", None);
    assert_eq!(ended(&bed, &started), RunState::Completed);
    let conversation = started.conversation_id.as_str();
    let answer = answered(conversation);
    assert!(answer.contains("A change starts a turn"), "{answer}");
    let listed = |id: &str| {
        let list = json!({"action": "list"});
        fake::script(&bed.endpoint, vec![calls(id, list), Reply::text("Listed.")]);
        let asked = turn(&bed, "What do you watch?", Some(conversation));
        assert_eq!(ended(&bed, &asked), RunState::Completed);
        answered(conversation)
    };
    let list = listed("l1");
    assert!(
        list.contains(", wakes you") && !list.contains("starts a turn"),
        "{list}"
    );

    let set = |field: &str, value: &str| {
        let mut row = bed.facade.make_value(CONVERSATION).unwrap();
        row.set("conversationId", Value::string(conversation));
        row.set(
            field,
            if value.is_empty() {
                Value::Null
            } else {
                Value::string(value)
            },
        );
        row.update(&bed.facade).unwrap();
    };
    let may = || super::wake::may_wake(&bed.facade, conversation).unwrap();
    assert!(may());
    for (field, value, before) in [
        ("surfaceEnumId", crate::prompt::Surface::Job.enum_id(), "AgsfDrawer"),
        ("isPrivate", "Y", "N"),
        ("parentRunId", started.run_id.as_str(), ""),
        ("statusId", "AgcArchived", "AgcActive"),
    ] {
        set(field, value);
        assert!(!may(), "{field}");
        set(field, before);
        assert!(may(), "{field}");
    }
    // nor for a user the agent is not offered to
    let offer = |permission: Value| {
        let mut row = bed.facade.make_value("moqui.agent.AgentDefinition").unwrap();
        row.set("agentId", Value::string("assist"));
        row.set("usePermissionId", permission);
        row.update(&bed.facade).unwrap();
    };
    offer(Value::string("TestOffer"));
    assert!(!may(), "usePermissionId");
    offer(Value::Null);
    assert!(may(), "usePermissionId");
    set("parentRunId", &started.run_id);
    begun("c2");
    let started = turn(&bed, "Once more", Some(conversation));
    assert_eq!(ended(&bed, &started), RunState::Completed);
    let answer = answered(conversation);
    assert!(
        answer.contains("No change starts a turn") && answer.contains("at the next turn"),
        "{answer}"
    );
    let list = listed("l2");
    assert!(
        list.contains(", asks to wake you") && list.contains("No change starts a turn"),
        "{list}"
    );
    // nor does one that ended, which is listed until its agent was told of that
    set("parentRunId", "");
    let watch_id = watches(&bed, conversation)[0].watch_id.clone();
    assert!(super::end(&bed.facade, &watch_id, super::EndReason::Expired).unwrap());
    let place = watch::Place {
        factory: Arc::clone(&bed.factory),
        facade: bed.facade.clone(),
        asker: super::Asker::Run(started.run_id.clone()),
        conversation_id: conversation.to_string(),
        agent_id: "assist".to_string(),
        user_id: USER.to_string(),
        own: false,
    };
    let ToolOutcome::Done(list) = watch::list(&place) else {
        panic!("no list");
    };
    let list = list.text;
    assert!(
        list.contains(&watch_id) && list.contains("expired") && !list.contains("wake"),
        "{list}"
    );
}

/// A call of the drawer's as `user`.
fn drawer(user: &str, name: &str, params: Json) -> crate::assist::Answer {
    moqui_core::user::as_user(user, || {
        crate::assist::call(name, &crate::assist::Params::of_json(&params))
    })
    .unwrap()
}

#[test]
fn a_person_sees_what_their_agents_watch_and_ends_it() {
    let bed = bed("lists", "");
    let _entered = bed.ctx.enter();
    grant(&bed.facade, USER, WATCH_ALL);
    create(&bed.facade, EMAIL, &[("emailMessageId", "E2"), ("subject", "Another")]);
    let start = |id: &str| json!({"action": "start", "entity": EMAIL, "id": id});
    fake::script(
        &bed.endpoint,
        vec![calls("c1", start("E1")), calls("c2", start("E2")), Reply::text("Both.")],
    );
    let started = turn(&bed, "Watch both", None);
    assert_eq!(ended(&bed, &started), RunState::Completed);
    let watching = |user: &str| {
        drawer(user, "tasks", json!({})).unwrap()["watching"]
            .as_array()
            .unwrap()
            .clone()
    };
    let both = watching(USER);
    let summaries: Vec<&str> = both.iter().map(|one| one["summary"].as_str().unwrap()).collect();
    assert_eq!(summaries, ["EmailMessage E2", "EmailMessage E1"]);
    assert!(watching(OTHER).is_empty());
    let first = json!({"watchId": both[0]["watchId"]});
    assert_eq!(drawer(OTHER, "stopWatch", first.clone()).unwrap_err().status, 404);
    assert_eq!(drawer(USER, "stopWatch", first).unwrap()["stopped"], true);
    assert_eq!(watching(USER).len(), 1);
    // what a preview stops stands on, as its row does once the preview is over
    let standing = || bed.facade.watches().standing().len();
    assert_eq!(standing(), 1);
    bed.facade.set_sim_active(true);
    let previewed = super::end(
        &bed.facade,
        both[1]["watchId"].as_str().unwrap(),
        super::EndReason::Stopped,
    );
    bed.facade.set_sim_active(false);
    assert!(previewed.unwrap() && standing() == 1);
    // a conversation put away watches nothing
    drawer(USER, "archive", json!({"conversationId": started.conversation_id})).unwrap();
    assert!(watching(USER).is_empty());
}
