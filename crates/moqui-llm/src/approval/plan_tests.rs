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
//! Plan against the scripted fake provider on the in-memory database: what [`super::request`] refuses, the note that
//! tells the model its mode (at the end of the history, again after a compaction), a card that waited when Plan was
//! turned on, and a worker in its manager's mode. Every tool's writes are in the host's `tests/it/plan_mode.rs`.

use std::sync::Arc;
use std::time::Duration;

use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::mode::{self, Mode, PlanAllows};
use super::*;
use crate::provider::fake::{self, Step};
use crate::provider::CancelToken;
use crate::run::context::{Approvals, Budget, Spill, ToolCallRef, UserRef};
use crate::run::{AgentDef, RunState, StartRequest};
use crate::tools::tests::{calls, TEST_CAP};
use crate::tools::ClientCaps;

pub(crate) const USER: &str = "plan.tester";
pub(crate) const WAIT: Duration = Duration::from_secs(15);

pub(crate) struct Bed {
    pub(crate) ctx: ExecutionContext,
    pub(crate) factory: Arc<ExecutionContextFactory>,
    pub(crate) facade: EntityFacade,
    pub(crate) endpoint: String,
}

pub(crate) fn bed(name: &str) -> Bed {
    let endpoint = format!("plan-{name}");
    let conf = format!(
        r#"<moqui-conf><llm-facade>
            <endpoint id="{endpoint}" protocol="fake"/>
            <model id="{endpoint}" endpoint="{endpoint}" name="fake-1" context-window="32768"/>
            <bind feature="assist" model="{endpoint}" reasoning="none"/>
        </llm-facade></moqui-conf>"#
    );
    let ctx = ExecutionContextFactory::test_context_in(
        &conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    ctx.factory().set_entity(facade.clone());
    fake::clear(&endpoint);
    row(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", USER), ("username", USER), ("userFullName", "Plan Tester")],
    );
    crate::run::grant_agent_use(&facade, USER);
    for (id, modes) in [("assist", "manual,plan"), ("helper", "")] {
        row(
            &facade,
            "moqui.agent.AgentDefinition",
            &[
                ("agentId", id),
                ("agentName", id),
                ("featureId", "assist"),
                ("surfaces", "drawer"),
                ("modes", modes),
            ],
        );
    }
    Bed {
        factory: Arc::clone(ctx.factory()),
        ctx,
        facade,
        endpoint,
    }
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (field, text) in fields {
        value.set(*field, Value::string(*text));
    }
    value.create(facade).unwrap();
}

pub(crate) fn tool_step(id: &str, name: &str, arguments: Json) -> fake::Reply {
    fake::Reply::steps(vec![
        Step::Tool {
            id: id.to_string(),
            name: name.to_string(),
            arguments: arguments.to_string(),
            pieces: 1,
        },
        Step::Finish("tool_calls".to_string()),
    ])
}

/// A drawer message in `conversation` (a new one for none), in `mode` when given, answered by `replies`: the run and
/// its conversation, settled.
pub(crate) fn say(
    bed: &Bed,
    conversation: Option<&str>,
    text: &str,
    mode: Option<Mode>,
    replies: Vec<fake::Reply>,
) -> (String, String, RunState) {
    fake::script(&bed.endpoint, replies);
    let started = run::start_run(
        &bed.factory,
        &StartRequest {
            user_id: USER.to_string(),
            conversation_id: conversation.map(str::to_string),
            text: text.to_string(),
            extra_caps: vec![TEST_CAP.to_string()],
            mode,
            ..StartRequest::default()
        },
    )
    .unwrap();
    let state = run::wait_for(&bed.factory, &started.run_id, WAIT).unwrap();
    (started.run_id, started.conversation_id, state)
}

pub(crate) fn choose(bed: &Bed, conversation_id: &str, mode: Mode) {
    run::in_tx(&bed.facade, || mode::choose(&bed.facade, conversation_id, mode)).unwrap();
}

/// The messages of the last request: role and text.
pub(crate) fn sent(bed: &Bed) -> Vec<(String, String)> {
    let requests = fake::requests(&bed.endpoint);
    requests.last().unwrap()["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| {
            let text = |key: &str| message[key].as_str().unwrap_or_default().to_string();
            (text("role"), text("text"))
        })
        .collect()
}

fn notes(messages: &[(String, String)]) -> Vec<String> {
    messages
        .iter()
        .filter(|(_, text)| text.starts_with("<mode name="))
        .map(|(_, text)| text.split('\n').next().unwrap_or_default().to_string())
        .collect()
}

/// Every kind of write is refused by [`request`] in Plan, with no row and before anything else is looked at, and the
/// call answers `plan_mode` however its tool words it; what Plan allows by name is asked for.
#[test]
fn a_write_is_not_asked_for_in_plan() {
    let bed = bed("request");
    let _entered = bed.ctx.enter();
    let user = UserRef {
        user_id: USER.to_string(),
        username: USER.to_string(),
    };
    let (agent, caps, cancel) = (AgentDef::default(), ClientCaps::of([]), CancelToken::new());
    let call = ToolCallRef {
        tool_call_id: "T1".to_string(),
        provider_call_id: "p1".to_string(),
        name: "some_tool".to_string(),
        classification: Classification::Read,
    };
    let mut budget = Budget::default();
    let mut sink = EventSink::new(&bed.factory, &bed.facade, "none", USER);
    let mut ctx = TurnContext {
        run: None,
        user: &user,
        agent: &agent,
        surface: Surface::Drawer,
        caps: &caps,
        budget: &mut budget,
        cancel: &cancel,
        events: &mut sink,
        screen: None,
        approvals: Approvals::new(ApprovalMode::Policy, true).with_run_mode(Mode::Plan),
        spill: Spill {
            result_cap: 0,
            list_limit: 0,
            run_id: None,
            tool_call_id: "T1",
        },
        call: &call,
    };
    for target_kind in [
        TargetKind::Screen,
        TargetKind::Service,
        TargetKind::Tool,
        TargetKind::File,
    ] {
        for classification in [
            Classification::Write,
            Classification::Destructive,
            Classification::External,
        ] {
            let mut asked = ApprovalRequest {
                target_kind,
                target_name: "x".to_string(),
                classification,
                ..ApprovalRequest::default()
            };
            let Requested::Refused(why) = request(&mut ctx, &asked) else {
                panic!("{target_kind:?} {classification:?} was not refused");
            };
            assert!(why.contains("plan_mode"), "{why}");
            let settled = mode::settle(&mut ctx, crate::tools::ToolOutcome::Failed("no".to_string()));
            assert!(
                matches!(&settled, crate::tools::ToolOutcome::Failed(text) if text.contains("plan_mode")),
                "{settled:?}"
            );
            // past the mode's check, only the missing run is in the way
            asked.plan_allows = Some(PlanAllows::PlanFile);
            asked.classification = Classification::Write;
            assert!(
                matches!(request(&mut ctx, &asked), Requested::Refused(why) if why.contains("needs a run")),
                "{target_kind:?}"
            );
        }
    }
    ctx.approvals.run_mode = Mode::Manual;
    assert!(mode::refuse(&ctx).is_none());
}

/// The note of the mode comes after the message it begins with, then nothing sent before it changes: a second change
/// while the run works is one more note at the end. The drawer's view and an export leave the notes out.
#[test]
fn the_model_is_told_its_mode_at_the_end_of_the_history() {
    let bed = bed("note");
    let _entered = bed.ctx.enter();
    let (run_id, conversation_id, state) = say(
        &bed,
        None,
        "Rename them all",
        Some(Mode::Plan),
        vec![
            tool_step("w1", "test_write", json!({"key": "plan-note"})),
            tool_step("a1", "test_ask", json!({"key": "Q1"})),
        ],
    );
    assert_eq!(state, RunState::InputRequired);
    let first = sent(&bed);
    assert_eq!(first[0].1, "Rename them all", "{first:?}");
    assert!(first[1].1.contains("present_plan"), "the rules: {first:?}");
    assert_eq!(notes(&first), ["<mode name=\"plan\">"]);
    assert!(first.last().unwrap().1.contains("plan_mode"), "{first:?}");
    assert!(calls("plan-note").is_empty(), "a write in Plan runs nothing");
    let run = run::load_run(&bed.facade, &run_id).unwrap().unwrap();
    assert_eq!(run.mode, Mode::Plan, "the run keeps the mode it started with");

    // the user goes back to Manual while the run waits
    choose(&bed, &conversation_id, Mode::Manual);
    fake::script(
        &bed.endpoint,
        vec![
            tool_step("w2", "test_write", json!({"key": "plan-note"})),
            fake::Reply::text("Done."),
        ],
    );
    run::submit_input(&bed.factory, &run_id, USER, "answer", "Blue", None).unwrap();
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    let last = sent(&bed);
    assert_eq!(last[..first.len()], first[..], "what was sent before is sent as it was");
    assert_eq!(notes(&last), ["<mode name=\"plan\">", "<mode name=\"manual\">"]);
    assert_eq!(calls("plan-note").len(), 1);
    let kinds = run::events::stored_after(&bed.facade, &run_id, 0, 1000).unwrap();
    assert_eq!(
        kinds
            .iter()
            .filter(|event| event.event_type == "mode.changed")
            .map(|event| event.payload["mode"].clone())
            .collect::<Vec<_>>(),
        [json!("plan"), json!("manual")]
    );

    // a message in the same mode adds no note
    say(
        &bed,
        Some(&conversation_id),
        "Thanks",
        None,
        vec![fake::Reply::text("Sure.")],
    );
    assert_eq!(notes(&sent(&bed)).len(), 2);
}

/// The mode outlives a compaction: the note it summarized away is said again at the end.
#[test]
fn a_compaction_keeps_the_mode() {
    let bed = bed("compact");
    let _entered = bed.ctx.enter();
    let mut conversation: Option<String> = None;
    for turn in 1..=5 {
        let (_, id, _) = say(
            &bed,
            conversation.as_deref(),
            &format!("Message {turn}"),
            (turn == 1).then_some(Mode::Plan),
            vec![fake::Reply::text("Yes.")],
        );
        conversation = Some(id);
    }
    let conversation = conversation.unwrap();
    assert_eq!(notes(&sent(&bed)), ["<mode name=\"plan\">"], "told once");
    bed.facade
        .find(run::CONVERSATION)
        .unwrap()
        .eq("conversationId", Value::string(&conversation))
        .update_all([("summarizeNext".to_string(), Value::string("Y"))])
        .unwrap();
    // the summary of the earlier messages, then the answer
    say(
        &bed,
        Some(&conversation),
        "Message 6",
        None,
        vec![fake::Reply::text("They planned."), fake::Reply::text("Yes.")],
    );
    let messages = sent(&bed);
    assert!(
        messages[0].1.contains("They planned.") && !messages.iter().any(|(_, text)| text == "Message 1"),
        "summarized: {messages:?}"
    );
    assert_eq!(notes(&messages), ["<mode name=\"plan\">"]);
    assert!(messages.last().unwrap().1.starts_with("<mode name="), "{messages:?}");
}

/// A card that waited when the user turned Plan on is theirs to approve: the write runs, and the next one is refused.
#[test]
fn a_card_that_waited_when_plan_was_turned_on_still_works() {
    let bed = bed("waiting");
    let _entered = bed.ctx.enter();
    let (run_id, conversation_id, state) = say(
        &bed,
        None,
        "Write both",
        None,
        vec![
            tool_step("w1", "test_approve", json!({"key": "plan-waited"})),
            tool_step("w2", "test_approve", json!({"key": "plan-after"})),
            fake::Reply::text("Here is the plan."),
        ],
    );
    assert_eq!(state, RunState::InputRequired);
    choose(&bed, &conversation_id, Mode::Plan);
    let approval_id = run::load_run(&bed.facade, &run_id).unwrap().unwrap().pause_ref.unwrap();
    decide(
        &bed.factory,
        &approval_id,
        &Decider::scripted(USER, Channel::Drawer),
        &Decision::Approve { arguments: None },
    )
    .unwrap();
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert_eq!(calls("plan-waited").len(), 1);
    assert!(calls("plan-after").is_empty());
    assert!(sent(&bed).last().unwrap().1.contains("plan_mode"));
}

/// A worker's run works in the narrower of its conversation's mode and its manager's, as the manager's is now.
#[test]
fn a_worker_is_never_wider_than_its_manager() {
    let bed = bed("worker");
    let _entered = bed.ctx.enter();
    let (manager, conversation_id, _) = say(
        &bed,
        None,
        "Plan it",
        Some(Mode::Plan),
        vec![fake::Reply::text("The plan.")],
    );
    fake::script(
        &bed.endpoint,
        vec![
            tool_step("w1", "test_write", json!({"key": "plan-worker"})),
            fake::Reply::text("I looked."),
        ],
    );
    let started = run::start_run(
        &bed.factory,
        &StartRequest {
            user_id: USER.to_string(),
            agent_id: "helper".to_string(),
            text: "Look at it".to_string(),
            extra_caps: vec![TEST_CAP.to_string()],
            parent_run_id: Some(manager),
            ..StartRequest::default()
        },
    )
    .unwrap();
    run::wait_for(&bed.factory, &started.run_id, WAIT).unwrap();
    let child = run::load_run(&bed.facade, &started.run_id).unwrap().unwrap();
    assert_eq!(child.mode, Mode::Plan, "it starts in its manager's mode");
    assert!(calls("plan-worker").is_empty(), "nor does it write");
    assert!(sent(&bed).last().unwrap().1.contains("plan_mode"));
    assert!(
        sent(&bed).iter().any(|(_, text)| text.contains("is planning")),
        "a worker is told to answer, not to present a plan: {:?}",
        sent(&bed)
    );
    choose(&bed, &conversation_id, Mode::Manual);
    assert_eq!(mode::of_run(&bed.facade, &child).unwrap(), Mode::Manual);
    choose(&bed, &child.conversation_id, Mode::Plan);
    assert_eq!(mode::of_run(&bed.facade, &child).unwrap(), Mode::Plan);
}
