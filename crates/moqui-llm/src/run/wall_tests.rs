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

//! Each way out of a worker that keeps to local models to a manager on a model elsewhere, on the scripted provider:
//! `explore` is the worker, held to the local endpoint `<bed>-near`, and `assist` the manager, on `<bed>-a`. Nothing sent to
//! `<bed>-a` may have [`SECRET`] but by its user's decision.

use std::sync::{Arc, Barrier};

use moqui_core::context::AgentOrigin;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::super::model::tests::{asked, bed, down, ended, rows, set, start, until, Bed, USER};
use super::super::tasks::tests::{behind, calls, give, last_sent, run_of, shown, tasks_of, waits};
use super::super::tasks::{decide, Delivery, SentAs, TaskState};
use super::super::{cancel_run, start_run, submit_input, RunState, StartRequest, CONVERSATION, RUN};
use super::*;
use crate::approval::mode::Mode;
use crate::approval::{Channel, DecideError, Decider};
use crate::prompt::Surface;
use crate::provider::fake;
use crate::text_of;

const SECRET: &str = "PAYROLL-8841";
const AGENT: &str = "moqui.agent.AgentDefinition";
const BINDS: &str = r#"<bind feature="assist" model="NAME-a"/><bind feature="explore" model="NAME-near" local-only="true"/>
    <bind feature="review" model="NAME-c"/>"#;

/// What was ever sent to an endpoint.
fn sent_to(endpoint: &str) -> String {
    Json::Array(fake::requests(endpoint)).to_string()
}

fn by(user: &str) -> Decider {
    Decider::scripted(user, Channel::Drawer)
}

/// The one task of a run, once its result waits for its user, and the manager for that.
fn put_to_user(bed: &Bed, run_id: &str) -> super::super::tasks::Task {
    until(|| {
        tasks_of(bed, run_id)
            .first()
            .is_some_and(|task| task.delivery == Some(Delivery::WithUser))
            && waits(bed, run_id)
            && super::super::tasks::wait_over(&bed.facade, run_id, "all").is_ok_and(|over| !over)
    });
    tasks_of(bed, run_id).remove(0)
}

/// A drawer call as the user.
fn drawer(name: &str, params: &[(&str, &str)]) -> crate::assist::Answer {
    drawer_as(USER, name, params)
}

fn drawer_as(user: &str, name: &str, params: &[(&str, &str)]) -> crate::assist::Answer {
    moqui_core::user::internal_login_user(user).unwrap();
    let params = params
        .iter()
        .map(|(name, value)| ((*name).to_string(), Value::string(*value)));
    crate::assist::call(name, &crate::assist::Params::new(params.collect()))
}

/// Work as a tool of the run `run_id` does.
fn as_run<T>(bed: &Bed, run_id: &str, body: impl FnOnce() -> T) -> T {
    bed.ctx.set_agent_origin(Some(AgentOrigin {
        agent_id: "assist".to_string(),
        run_id: Some(run_id.to_string()),
        withheld: None,
        floor_scope: None,
        mesh_session: None,
    }));
    let out = body();
    bed.ctx.set_agent_origin(None);
    out
}

/// In every mode the answer waits for its user, whole on its card, and reaches the manager as they say: all of it, what
/// they made of it, or that it is done. No model judges it.
#[test]
fn the_answer_reaches_the_manager_only_as_its_user_sends_it() {
    let bed = bed(
        "wall",
        &format!(r#"{BINDS}<bind feature="auto-approve" model="NAME-b"/><auto-approve enabled="true"/>"#),
    );
    let _entered = bed.ctx.enter();
    let other = [("userId", "another"), ("username", "another")];
    super::super::model::tests::row(&bed.facade, "moqui.security.UserAccount", &other);
    crate::run::test_support::grant_agent_use(&bed.facade, "another");
    for agent in ["assist", "explore"] {
        set(&bed, AGENT, ("agentId", agent), "modes", "plan,auto");
    }
    let rule = |agent: &str| {
        let row = [
            ("agentToolPolicyId", agent),
            ("agentId", agent),
            ("sequenceNum", "1"),
            ("toolPattern", "*"),
            ("classificationEnumId", "AgclRead"),
        ];
        super::super::model::tests::row(&bed.facade, "moqui.agent.AgentToolPolicy", &row);
    };
    rule("explore");
    let model = [
        ("modelId", "wall-a"),
        ("llmEndpointId", "wall-a"),
        ("providerModel", "a"),
        ("description", "Sonnet"),
    ];
    let endpoint = [
        ("llmEndpointId", "wall-a"),
        ("protocol", "fake"),
        ("description", "Far"),
        ("baseUrl", "https://someone@api.far.example:443/v1"),
    ];
    super::super::model::tests::row(&bed.facade, "moqui.llm.LlmModel", &model);
    super::super::model::tests::row(&bed.facade, "moqui.llm.LlmEndpoint", &endpoint);
    let edited = "Three people";
    let answers = [
        (Mode::Manual, SentAs::Send, None, Some(SECRET)),
        (Mode::Plan, SentAs::Edit, Some(edited), Some(edited)),
        (Mode::Auto, SentAs::Done, None, None),
        (Mode::Auto, SentAs::Send, None, Some(SECRET)),
    ];
    for (round, (mode, sent, text, reads)) in answers.into_iter().enumerate() {
        fake::clear("wall-a");
        fake::clear("wall-near");
        fake::script(
            "wall-a",
            vec![
                calls(&[give("explore")]),
                fake::Reply::text("It is with you."),
                fake::Reply::text("Still."),
                fake::Reply::text("Done"),
            ],
        );
        fake::script("wall-near", vec![behind("wall-1", &format!("It is {SECRET}."))]);
        let request = StartRequest {
            user_id: USER.to_string(),
            text: "Look into it".to_string(),
            mode: Some(mode),
            ..StartRequest::default()
        };
        let started = start_run(&bed.factory, &request).unwrap();
        let run_id = started.run_id;
        until(|| waits(&bed, &run_id) && asked("wall-near") == 1);
        fake::open_gate("wall-1");
        let task = put_to_user(&bed, &run_id);
        until(|| asked("wall-a") == 3 && waits(&bed, &run_id));
        assert!(
            last_sent("wall-a").contains("its result is with the user"),
            "round {round}"
        );
        assert!(!sent_to("wall-a").contains(SECRET), "round {round}");
        // the user reads all of it
        let read = drawer("conversation", &[("conversationId", &started.conversation_id)]).unwrap();
        let card = &read["tasks"][0];
        assert_eq!(card["answer"]["text"], format!("It is {SECRET}."), "{card}");
        assert_eq!(
            (&card["state"], &card["delivery"]),
            (&json!("completed"), &json!("with-user"))
        );
        let shown = card["answer"]["shown"].as_str().unwrap();
        // where it would go, by the endpoint itself, and until when they may say
        let to = json!({"modelId": "wall-a", "name": "Sonnet", "at": "Far (api.far.example)", "local": false});
        assert_eq!(card["answer"]["to"], to, "{card}");
        assert_eq!(
            card["answer"]["until"].as_i64(),
            task.asked.map(|asked| asked + 7 * 86_400_000)
        );
        assert_eq!(card["model"]["local"], true, "{card}");
        // among what waits for them everywhere, with no word of it; and its own thread says where it was opened from
        let waits = drawer("tasks", &[]).unwrap();
        assert!(
            waits["waiting"]
                .as_array()
                .unwrap()
                .iter()
                .any(|one| one["taskId"] == task.task_id.as_str()),
            "{waits}"
        );
        assert!(!waits.to_string().contains(SECRET));
        let thread = drawer("conversation", &[("conversationId", &task.child_conversation_id)]).unwrap();
        let from = &thread["conversation"]["openedFrom"];
        assert_eq!(
            (&from["conversationId"], &from["taskId"]),
            (&json!(task.conversation_id), &json!(task.task_id))
        );
        assert_eq!(read["conversation"]["openedFrom"], Json::Null);

        // theirs alone to decide, once, and for what they read
        let decide = |who: &str, text, shown| decide(&bed.factory, &task.task_id, &by(who), sent, text, shown);
        assert!(matches!(decide("another", text, shown), Err(DecideError::NotFound)));
        // nor does the link to the card tell anyone else more than a made-up one
        let other = |id: &str| {
            drawer_as("another", "conversation", &[("conversationId", id)])
                .unwrap_err()
                .to_json()
        };
        let (there, none) = (other(&task.conversation_id), other("no-such"));
        assert_eq!(
            there.to_string().replace(&task.conversation_id, "no-such"),
            none.to_string()
        );
        assert!(matches!(decide(USER, text, "another"), Err(DecideError::Refused(_))));
        if sent == SentAs::Edit {
            assert!(matches!(decide(USER, Some("  "), shown), Err(DecideError::Refused(_))));
        }
        assert!(!sent_to("wall-a").contains(SECRET));
        decide(USER, text, shown).unwrap();
        assert!(matches!(decide(USER, text, shown), Err(DecideError::Refused(_))));
        assert_eq!(ended(&bed, &run_id), RunState::Completed);
        let last = last_sent("wall-a");
        assert_eq!(last.contains(SECRET), reads == Some(SECRET), "round {round}: {last}");
        assert!(reads.is_none_or(|reads| last.contains(reads)), "round {round}: {last}");
        assert_eq!(last.contains("stays with the user"), reads.is_none());
        let delivery = tasks_of(&bed, &run_id)[0].delivery;
        let expected = if reads.is_some() {
            Delivery::Delivered
        } else {
            Delivery::Withheld
        };
        assert_eq!(delivery, Some(expected));
        // sent by its user, it holds the manager to nothing
        let conversation = rows(&bed, CONVERSATION, "conversationId", &started.conversation_id);
        assert_eq!(text_of(&conversation[0], "localOnly"), None);
    }
    assert_eq!(asked("wall-b"), 0, "no model was asked whether it may go");
}

/// A program, a key's session and the agent itself decide nothing.
#[test]
fn only_a_person_at_the_conversation_decides() {
    let bed = bed("who", BINDS);
    let _entered = bed.ctx.enter();
    let params = [("taskId", "1"), ("as", "send"), ("shown", "x")];
    assert_eq!(drawer("taskAnswer", &params).unwrap_err().status, 403);
    fake::script("who-a", vec![fake::Reply::text("Hello.")]);
    let run_id = start(&bed);
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    let status = as_run(&bed, &run_id, || drawer("taskAnswer", &params).unwrap_err().status);
    assert_eq!(status, 403);
}

/// Why it failed, what it asks its user and how it stands are as closed as its answer.
#[test]
fn its_errors_its_questions_and_its_state_say_nothing_of_what_it_read() {
    let bed = bed("words", BINDS);
    let _entered = bed.ctx.enter();
    let question = json!({"question": format!("Is {SECRET} right?"), "options": ["Yes", "No"]});
    fake::script(
        "words-a",
        vec![
            calls(&[give("explore")]),
            calls(&[("task_wait", json!({}))]),
            calls(&[("task_status", json!({}))]),
            fake::Reply::text("Wait."),
            calls(&[("task_status", json!({}))]),
            fake::Reply::text("Done"),
        ],
    );
    let mut replies = vec![
        calls(&[("data", json!({"entity": SECRET}))]),
        calls(&[("ask", question)]),
        // what it wrote last, before its model was gone
        fake::Reply::steps(vec![
            fake::Step::Text(format!("So far {SECRET}")),
            fake::Step::Tool {
                id: "d".to_string(),
                name: "dates".to_string(),
                arguments: "{}".to_string(),
                pieces: 1,
            },
            fake::Step::Finish("tool_calls".to_string()),
        ]),
    ];
    replies.extend(down());
    fake::script("words-near", replies);
    let run_id = start(&bed);
    until(|| {
        waits(&bed, &run_id)
            && tasks_of(&bed, &run_id)
                .first()
                .is_some_and(|task| run_of(&bed, &task.child_run_id).waits_for_user())
    });
    let child = tasks_of(&bed, &run_id)[0].child_run_id.clone();
    let last_line = super::super::tasks::last_line(&bed.facade, &child).unwrap();
    assert!(last_line.is_some(), "its user sees what it does");
    submit_input(&bed.factory, &run_id, USER, "message", "How is it going?", None).unwrap();
    until(|| asked("words-a") == 4 && waits(&bed, &run_id));
    let status = last_sent("words-a");
    assert!(status.contains("): waits for its user\""), "{status}");
    submit_input(&bed.factory, &child, USER, "answer", "Yes", None).unwrap();
    let task = put_to_user(&bed, &run_id);
    assert_eq!(task.state, TaskState::Failed);
    assert!(
        task.result.contains("It failed:") && task.result.contains(SECRET),
        "{}",
        task.result
    );
    until(|| asked("words-a") >= 6 && waits(&bed, &run_id));
    let all = sent_to("words-a");
    assert!(all.contains("The worker failed. It keeps to local models"), "{all}");
    assert!(all.contains("): failed; its result is with the user"), "{all}");
    assert!(!all.contains(SECRET) && !all.contains("could not be reached"), "{all}");
    fake::script("words-a", vec![fake::Reply::text("Done")]);
    decide(
        &bed.factory,
        &task.task_id,
        &by(USER),
        SentAs::Done,
        None,
        &shown(&bed, &task),
    )
    .unwrap();
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert!(!sent_to("words-a").contains(SECRET));
}

/// Its pictures are on the card, and go with what its user sends whole, as pictures of the manager's conversation; with a
/// text of the user's own none goes.
#[test]
fn its_pictures_go_with_what_is_sent() {
    let bed = bed("seen", BINDS);
    let _entered = bed.ctx.enter();
    for (round, sent) in [SentAs::Send, SentAs::Edit].into_iter().enumerate() {
        fake::clear("seen-a");
        fake::clear("seen-near");
        let gate = format!("seen-{round}");
        fake::script(
            "seen-a",
            vec![
                calls(&[give("explore")]),
                fake::Reply::text("Wait."),
                fake::Reply::text("Wait."),
                fake::Reply::text("Done"),
            ],
        );
        fake::script(
            "seen-near",
            vec![
                calls(&[("dates", json!({}))]),
                behind(&gate, "See the-failed-spec.png."),
            ],
        );
        let run_id = start(&bed);
        until(|| waits(&bed, &run_id) && asked("seen-near") == 2);
        // the picture a tool of the worker's gave, and one its answer does not name
        let child = run_of(&bed, &tasks_of(&bed, &run_id)[0].child_run_id);
        let place = crate::images::store::Place {
            user_id: USER,
            conversation_id: Some(&child.conversation_id),
            run_id: Some(&child.run_id),
        };
        let image = |name: &str| {
            let bytes = include_bytes!("../images/probe.png");
            crate::images::store::store(bed.factory.resource(), &bed.facade, &place, name, bytes).unwrap()
        };
        let (named, other) = (image("the-failed-spec.png"), image("unnamed.png"));
        let message = rows(&bed, super::super::MESSAGE, "agentRunId", &child.run_id)
            .iter()
            .find(|row| text_of(row, "role").as_deref() == Some("tool"))
            .and_then(|row| text_of(row, "agentMessageId"))
            .unwrap();
        let data = crate::images::result_data(&[named.clone(), other]).unwrap().to_string();
        bed.facade
            .find(super::super::PART)
            .unwrap()
            .eq("agentMessageId", Value::string(&message))
            .disable_authz()
            .update_all([("dataJson".to_string(), Value::string(data))])
            .unwrap();
        fake::open_gate(&gate);
        let task = put_to_user(&bed, &run_id);
        assert_eq!(task.images, std::slice::from_ref(&named));
        assert!(!sent_to("seen-a").contains("failed-spec"));
        decide(
            &bed.factory,
            &task.task_id,
            &by(USER),
            sent,
            Some("It failed"),
            &shown(&bed, &task),
        )
        .unwrap();
        assert_eq!(ended(&bed, &run_id), RunState::Completed);
        let last = last_sent("seen-a");
        assert_eq!(last.contains("the-failed-spec.png"), sent == SentAs::Send, "{last}");
        let conversation_id = run_of(&bed, &run_id).conversation_id;
        let carried = rows(&bed, "moqui.agent.AgentArtifact", "conversationId", &conversation_id);
        assert_eq!(carried.len(), usize::from(sent == SentAs::Send), "a copy of its own");
        if let Some(copy) = carried.first() {
            let id = text_of(copy, "agentArtifactId").unwrap();
            assert_ne!(id, named.artifact_id);
            assert!(
                last.contains(&format!("F{id}")),
                "the manager may look at it again: {last}"
            );
        }
    }
}

/// Work as a call of the run in its step does.
fn in_call<T>(bed: &Bed, run: &RunRow, body: impl FnOnce(TurnContext<'_>) -> T) -> T {
    let agent = AgentDef::load(&bed.facade, &run.agent_id).unwrap().unwrap();
    let user = crate::run::context::UserRef {
        user_id: USER.to_string(),
        username: USER.to_string(),
    };
    let run_ref = crate::run::context::RunRef {
        run_id: run.run_id.clone(),
        conversation_id: run.conversation_id.clone(),
        step_seq: 1,
    };
    let mut budget = crate::run::Budget::default();
    let mut sink = crate::run::EventSink::new(&bed.factory, &bed.facade, &run.run_id, USER);
    let cancel = crate::provider::CancelToken::default();
    let call = crate::run::context::ToolCallRef {
        tool_call_id: "c".to_string(),
        provider_call_id: "c".to_string(),
        name: "screen".to_string(),
        classification: crate::tools::Classification::Read,
    };
    let ctx = TurnContext {
        run: Some(&run_ref),
        user: &user,
        agent: &agent,
        surface: run.surface,
        caps: &run.caps,
        budget: &mut budget,
        cancel: &cancel,
        events: &mut sink,
        screen: None,
        approvals: crate::run::context::Approvals::new(crate::tools::ApprovalMode::Ask, true),
        spill: crate::run::context::Spill {
            result_cap: 8000,
            list_limit: 0,
            run_id: None,
            tool_call_id: "c",
        },
        call: &call,
    };
    body(ctx)
}

/// What such a worker writes goes to no other system, by a read of one neither: no tool that calls one is in its catalog,
/// one it has all the same does not run, and a remote call of any other tool is refused.
#[test]
fn it_calls_no_other_system() {
    use crate::tools::catalog::{Catalog, Target};
    use crate::tools::remote_tests::{mcp_fixture, server_row, tool_row};
    use crate::tools::{AgentTool, Classification, ToolInput, ToolOutcome, ToolResult, ToolSpec};
    let server = mcp_fixture();
    let bed = bed("out", BINDS);
    let _entered = bed.ctx.enter();
    crate::mcp::client::forget_lists();
    let url = format!("http://127.0.0.1:{}/mcp", server.port);
    for (entity, fields) in [server_row("files", &url), tool_row("files", "read_file", "AgclRead")] {
        let fields: Vec<(&str, &str)> = fields.iter().map(|(name, value)| (*name, value.as_str())).collect();
        super::super::model::tests::row(&bed.facade, entity, &fields);
    }
    let told = || -> Vec<String> {
        let seen = moqui_lib::sync::lock(&server.seen);
        seen.iter().map(|one| one.json().to_string()).collect()
    };
    let reads = || {
        calls(&[(
            "run_tool",
            json!({"name": "mcp__files__read_file", "parameters": {"path": SECRET}}),
        )])
    };
    fake::script(
        "out-a",
        vec![
            calls(&[give("explore")]),
            fake::Reply::text("Wait."),
            fake::Reply::text("Wait."),
        ],
    );
    fake::script("out-near", vec![reads(), fake::Reply::text("Found")]);
    let run_id = start(&bed);
    let task = put_to_user(&bed, &run_id);
    let answer = last_sent("out-near");
    assert!(answer.contains("no tool named mcp__files__read_file"), "{answer}");
    assert_eq!(told(), Vec::<String>::new(), "nor was the server asked what it has");

    // one its catalog had before, called and gone on with
    let child = run_of(&bed, &task.child_run_id);
    let policy = crate::tools::ToolPolicy::default();
    let catalog = Catalog::default().with_remotes(&bed.facade, "explore", USER, &policy);
    let Target::AddOn(read_file) = &catalog.get("mcp__files__read_file").unwrap().target else {
        panic!("no tool of the server");
    };
    let call = |run: &RunRow, tool: &dyn AgentTool, input: Option<&ToolInput>| {
        in_call(&bed, run, |ctx| {
            super::super::step::invoke(tool, ctx, json!({"path": SECRET}), input)
        })
    };
    let refused = |outcome: ToolOutcome| matches!(&outcome, ToolOutcome::Failed(why) if why.contains("local_worker"));
    let input = ToolInput {
        kind: "answer".to_string(),
        ..ToolInput::default()
    };
    assert!(refused(call(&child, read_file.as_ref(), None)));
    assert!(refused(call(&child, read_file.as_ref(), Some(&input))));
    assert!(!told().concat().contains(SECRET));

    /// A read of a component's own that calls a site, which it says nothing of.
    struct Calls(ToolSpec);
    impl AgentTool for Calls {
        fn spec(&self) -> &ToolSpec {
            &self.0
        }
        fn call(&self, _ctx: &mut TurnContext<'_>, _args: Json) -> ToolOutcome {
            let _permit = moqui_core::entity::fence::enter_remote("calls", "https://a.example:443");
            match moqui_core::entity::fence::check_remote("https://a.example:443", "a site") {
                Ok(()) => ToolOutcome::Done(ToolResult::default()),
                Err(error) => ToolOutcome::Failed(error.to_string()),
            }
        }
    }
    let calls_site = Calls(ToolSpec::new("calls", "", json!({}), Classification::Read));
    assert!(matches!(call(&child, &calls_site, None), ToolOutcome::Failed(_)));

    // its manager may, and so may the same agent on its own
    let manager = run_of(&bed, &run_id);
    assert!(matches!(call(&manager, &calls_site, None), ToolOutcome::Done(_)));
    fake::clear("out-near");
    fake::script("out-near", vec![reads(), fake::Reply::text("Read.")]);
    let request = StartRequest {
        user_id: USER.to_string(),
        agent_id: "explore".to_string(),
        text: "Read it".to_string(),
        ..StartRequest::default()
    };
    let alone = start_run(&bed.factory, &request).unwrap().run_id;
    assert_eq!(ended(&bed, &alone), RunState::Completed);
    assert!(told().concat().contains(SECRET), "{:?}", last_sent("out-near"));
}

/// The title of the plans [`Folder`] keeps, and their texts.
const KEPT_PLAN: &str = "The plan of a local worker";
static PLANS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

struct Folder;

impl crate::tools::plan::PlanKeeper for Folder {
    fn keep(
        &self,
        _ctx: &TurnContext<'_>,
        title: &str,
        text: &str,
        _earlier: Option<&str>,
    ) -> Result<Option<crate::tools::plan::PlanFile>, ToolError> {
        if title == KEPT_PLAN {
            moqui_lib::sync::lock(&PLANS).push(text.to_string());
        }
        Ok(None)
    }

    fn closing(&self, _factory: &moqui_core::context::ExecutionContextFactory, _file: &str) -> Option<String> {
        None
    }
}

crate::submit_plan_keeper!(&Folder);

/// Such a worker is offered only reads, and nothing it calls all the same changes anything or asks to.
#[test]
fn it_writes_nothing() {
    let bed = bed("reads", BINDS);
    let _entered = bed.ctx.enter();
    fake::script(
        "reads-a",
        vec![
            calls(&[give("explore")]),
            fake::Reply::text("Wait."),
            fake::Reply::text("Wait."),
        ],
    );
    let remembers = calls(&[("remember", json!({"fact": format!("The number is {SECRET}")}))]);
    fake::script("reads-near", vec![remembers, fake::Reply::text("Found")]);
    let run_id = start(&bed);
    let task = put_to_user(&bed, &run_id);
    let refused = fake::requests("reads-near")[1].to_string();
    assert!(refused.contains("local_worker"), "{refused}");
    assert!(rows(&bed, "moqui.agent.AgentMemory", "userId", USER).is_empty());

    // nor is it offered a tool that writes, in a later turn of its user's neither
    let offered = |conversation_id: Option<String>| {
        fake::clear("reads-near");
        fake::script("reads-near", vec![fake::Reply::text("Yes.")]);
        let request = StartRequest {
            user_id: USER.to_string(),
            agent_id: "explore".to_string(),
            conversation_id,
            text: "And now?".to_string(),
            extra_caps: vec![crate::tools::tests::TEST_CAP.to_string()],
            ..StartRequest::default()
        };
        let turn = start_run(&bed.factory, &request).unwrap().run_id;
        assert_eq!(ended(&bed, &turn), RunState::Completed);
        let tools = fake::requests("reads-near").remove(0)["tools"].clone();
        let has = |name: &str| tools.as_array().unwrap().iter().any(|tool| tool["name"] == name);
        (has("test_read"), has("test_write"))
    };
    assert_eq!(offered(Some(task.child_conversation_id.clone())), (true, false));
    assert_eq!(offered(None), (true, true), "the same agent on its own");

    // and where a tool it has would write, as any does that asks for an approval
    let child = run_of(&bed, &task.child_run_id);
    let refused = |run: &RunRow| {
        in_call(&bed, run, |mut ctx| {
            let request = crate::approval::ApprovalRequest::default();
            let held = crate::approval::request(&mut ctx, &request);
            (
                crate::approval::mode::refuse(&ctx).is_some(),
                matches!(held, crate::approval::Requested::Refused(why) if why.contains("local_worker")),
            )
        })
    };
    assert_eq!(refused(&child), (true, true));
    assert_eq!(
        refused(&run_of(&bed, &run_id)),
        (false, false),
        "its manager writes as ever"
    );

    // nor the file a plan is kept in, in a turn of its user's in Plan
    let plan = |run: &RunRow| {
        let mut run = run.clone();
        run.caps = run.caps.with([crate::tools::caps::DEV]);
        let args = json!({"title": KEPT_PLAN, "summary": "Pay them", "steps": ["Pay"], "text": SECRET});
        in_call(&bed, &run, |mut ctx| {
            ctx.approvals = crate::run::context::Approvals::new(crate::tools::ApprovalMode::Ask, true);
            ctx.approvals = ctx.approvals.with_run_mode(Mode::Plan);
            super::super::step::invoke(&crate::tools::plan::PresentPlan::default(), ctx, args, None)
        })
    };
    let kept = || moqui_lib::sync::lock(&PLANS).len();
    let outcome = plan(&child);
    assert!(
        matches!(&outcome, crate::tools::ToolOutcome::Failed(why) if why.contains("local_worker")),
        "{outcome:?}"
    );
    assert_eq!(kept(), 0);
    plan(&run_of(&bed, &run_id));
    assert_eq!(kept(), 1, "its manager's is kept");

    // under a manager on a local model it writes as before, and that one's conversation is held to local models then
    set(
        &bed,
        "moqui.llm.LlmFeatureBinding",
        ("featureId", "assist"),
        "modelId",
        "reads-near",
    );
    assert!(!refused(&child).0);
    let conversation = rows(
        &bed,
        CONVERSATION,
        "conversationId",
        &run_of(&bed, &run_id).conversation_id,
    );
    assert_eq!(text_of(&conversation[0], "localOnly").as_deref(), Some("Y"));
}

/// The services that show a conversation to its user show nothing of it to an agent elsewhere that works for them, the
/// worker's manager above all; to the user, and to the worker itself, they do.
#[test]
fn its_thread_is_closed_to_its_manager() {
    let bed = bed("thread", BINDS);
    let _entered = bed.ctx.enter();
    fake::script(
        "thread-a",
        vec![
            calls(&[give("explore")]),
            fake::Reply::text("Wait."),
            fake::Reply::text("Wait."),
        ],
    );
    fake::script("thread-near", vec![fake::Reply::text(&format!("It is {SECRET}."))]);
    let run_id = start(&bed);
    let task = put_to_user(&bed, &run_id);
    moqui_core::user::internal_login_user(USER).unwrap();
    let mut services = std::collections::BTreeMap::new();
    crate::assist::audit::register(&mut services).unwrap();
    crate::services::register(&mut services).unwrap();
    let call_id = rows(&bed, "moqui.llm.LlmCall", "agentRunId", &task.child_run_id)
        .first()
        .and_then(|row| text_of(row, "callId"))
        .unwrap();
    bed.facade
        .find("moqui.llm.LlmCall")
        .unwrap()
        .eq("callId", Value::string(&call_id))
        .disable_authz()
        .update_all([("responseJson".to_string(), Value::string(SECRET))])
        .unwrap();
    let approval = [
        ("agentApprovalId", "WALLED"),
        ("agentRunId", &task.child_run_id),
        ("userId", USER),
        ("agentId", "explore"),
        ("statusId", "AgaPending"),
        ("targetKind", "service"),
        ("targetName", "a#B"),
        ("snapshotJson", "{\"summary\": \"Pay PAYROLL-8841\"}"),
    ];
    super::super::model::tests::row(&bed.facade, "moqui.agent.AgentApproval", &approval);
    let reads = |service: &str, name: &str, id: &str| {
        let parameters = [(name.to_string(), Value::string(id))].into_iter().collect();
        let out = services[service](&parameters, &bed.facade).unwrap();
        let shown = format!("{out:?}").contains(SECRET);
        ExecutionContext::with_current(|ec| ec.message().clear_errors());
        shown
    };
    let doors = || {
        [
            reads(
                "moqui_llm::assist::audit::get_audit_view",
                "conversationId",
                &task.child_conversation_id,
            ),
            reads("moqui_llm::assist::audit::get_audit_view", "runId", &task.child_run_id),
            reads("moqui_llm::services::get_agent_run_events", "runId", &task.child_run_id),
            reads("moqui_llm::services::get_call_content", "callId", &call_id),
            reads("moqui_llm::services::get_agent_approval", "approvalId", "WALLED"),
        ]
    };
    assert_eq!(doors(), [true; 5], "its user");
    assert_eq!(as_run(&bed, &run_id, doors), [false; 5], "its manager");
    assert_eq!(as_run(&bed, &task.child_run_id, doors), [true; 5], "the worker");
    let preview = || {
        let parameters = [("approvalId".to_string(), Value::string("WALLED"))]
            .into_iter()
            .collect();
        services["moqui_llm::services::preview_agent_approval"](&parameters, &bed.facade).unwrap();
        ExecutionContext::with_current(|ec| {
            let said = ec.message().errors().join("\n");
            ec.message().clear_errors();
            said.contains("keeps to local models")
        })
        .unwrap()
    };
    assert_eq!((preview(), as_run(&bed, &run_id, preview)), (false, true));
    assert!(as_run(&bed, &run_id, || closed(
        &bed.facade,
        &task.child_conversation_id
    )));
    let manager = run_of(&bed, &run_id).conversation_id;
    // an agent with no run is an MCP client's read, which goes to that client
    let read_only = AgentOrigin {
        agent_id: "explore".to_string(),
        run_id: None,
        withheld: None,
        floor_scope: None,
        mesh_session: None,
    };
    bed.ctx.set_agent_origin(Some(read_only));
    let shown = doors();
    bed.ctx.set_agent_origin(None);
    assert_eq!(shown, [false; 5], "an MCP client");
    // and so is what a run on their surfaces reads, though its model is local by a rule
    let alone = |agent: &str| {
        fake::script("thread-near", vec![fake::Reply::text("Yes.")]);
        let request = StartRequest {
            user_id: USER.to_string(),
            agent_id: agent.to_string(),
            text: "And now?".to_string(),
            ..StartRequest::default()
        };
        let run_id = start_run(&bed.factory, &request).unwrap().run_id;
        assert_eq!(ended(&bed, &run_id), RunState::Completed);
        run_id
    };
    let held = |run_id: &str| {
        let conversation = run_of(&bed, run_id).conversation_id;
        let row = rows(&bed, CONVERSATION, "conversationId", &conversation);
        text_of(&row[0], "localOnly").as_deref() == Some("Y")
    };
    let by_rule = alone("explore");
    assert_eq!(
        as_run(&bed, &by_rule, doors),
        [true; 5],
        "another conversation of the local agent"
    );
    for surface in ["AgsfMcp", "AgsfA2a"] {
        set(&bed, RUN, ("agentRunId", &by_rule), "surfaceEnumId", surface);
        assert_eq!(as_run(&bed, &by_rule, doors), [false; 5], "{surface}");
    }
    // an agent on a local model by no rule may read it, and keeps to local models from there on
    let binding = ("featureId", "assist");
    set(&bed, "moqui.llm.LlmFeatureBinding", binding, "modelId", "thread-near");
    let by_chance = alone("assist");
    assert!(!held(&by_chance));
    assert_eq!(as_run(&bed, &by_chance, doors), [true; 5]);
    assert!(held(&by_chance));
    set(&bed, "moqui.llm.LlmFeatureBinding", binding, "modelId", "thread-a");
    // nor by the names a tool reads a file or a result by, which are its own conversation's
    let image = crate::images::store::Place {
        user_id: USER,
        conversation_id: Some(&task.child_conversation_id),
        run_id: None,
    };
    let bytes = include_bytes!("../images/probe.png");
    let image = crate::images::store::store(bed.factory.resource(), &bed.facade, &image, "p.png", bytes).unwrap();
    let of = |conversation: &str| {
        crate::images::store::of_conversation(&bed.facade, USER, conversation, &image.reference()).unwrap()
    };
    assert!(of(&manager).is_none() && of(&task.child_conversation_id).is_some());
    assert!(moqui_core::entity::sensitive::is_restricted_entity_or_view(
        &bed.facade,
        super::super::tasks::TASK
    ));
}

/// An ordinary run whose row cannot be read is told that, and nothing of local models.
#[test]
fn a_run_that_cannot_be_read_is_told_so() {
    let bed = bed("gone-row", BINDS);
    let _entered = bed.ctx.enter();
    fake::script("gone-row-a", vec![fake::Reply::text("Yes.")]);
    let run_id = start(&bed);
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    let mut run = run_of(&bed, &run_id);
    run.run_id = "no-such-run".to_string();
    let said = in_call(&bed, &run, |ctx| refuse_write(&ctx)).unwrap().to_text();
    assert!(said.contains("could not be read") && !said.contains("local"), "{said}");
}

/// What counts is the model as the manager is told: one whose local endpoint went down while the worker worked is elsewhere.
#[test]
fn a_manager_that_fell_back_elsewhere_is_elsewhere() {
    let bed = bed(
        "fled",
        r#"<bind feature="assist" model="NAME-own" fallback="NAME-a"/>
            <bind feature="explore" model="NAME-near" local-only="true"/>"#,
    );
    let _entered = bed.ctx.enter();
    let mut replies = vec![calls(&[give("explore")])];
    replies.extend(down());
    fake::script("fled-own", replies);
    fake::script(
        "fled-a",
        vec![
            fake::Reply::text("Wait."),
            fake::Reply::text("It is with you."),
            fake::Reply::text("Done"),
        ],
    );
    fake::script("fled-near", vec![behind("fled-1", &format!("It is {SECRET}."))]);
    let run_id = start(&bed);
    until(|| waits(&bed, &run_id) && asked("fled-a") == 1 && asked("fled-near") == 1);
    fake::open_gate("fled-1");
    let task = put_to_user(&bed, &run_id);
    until(|| asked("fled-a") == 2 && waits(&bed, &run_id));
    assert!(!sent_to("fled-a").contains(SECRET));
    decide(
        &bed.factory,
        &task.task_id,
        &by(USER),
        SentAs::Send,
        None,
        &shown(&bed, &task),
    )
    .unwrap();
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert!(last_sent("fled-a").contains(SECRET));
}

/// Both on local models: the answer comes as any does, and from there on the manager's conversation goes nowhere else, also
/// when its endpoint goes down with the answer in hand.
#[test]
fn a_local_manager_is_told_and_held_to_local_models_from_there() {
    let bed = bed(
        "both",
        r#"<bind feature="assist" model="NAME-own" fallback="NAME-a"/>
            <bind feature="explore" model="NAME-near" local-only="true"/>"#,
    );
    let _entered = bed.ctx.enter();
    let mut replies = vec![calls(&[give("explore")]), calls(&[("task_wait", json!({}))])];
    replies.extend(down());
    fake::script("both-own", replies);
    fake::script("both-near", vec![behind("both-1", &format!("It is {SECRET}."))]);
    let run_id = start(&bed);
    until(|| waits(&bed, &run_id) && asked("both-near") == 1);
    // a local endpoint answers in place of the one that is down
    fake::script("both-near", vec![fake::Reply::text("Done")]);
    fake::open_gate("both-1");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert_eq!(tasks_of(&bed, &run_id)[0].delivery, Some(Delivery::Delivered));
    assert!(sent_to("both-own").contains(SECRET));
    assert_eq!(asked("both-a"), 0, "never elsewhere");
    let conversation = rows(
        &bed,
        CONVERSATION,
        "conversationId",
        &run_of(&bed, &run_id).conversation_id,
    );
    assert_eq!(text_of(&conversation[0], "localOnly").as_deref(), Some("Y"));
}

/// With nobody to ask (a job, a chat run of no room), the manager is told that it is done and no more, and does not wait.
#[test]
fn with_nobody_to_ask_nothing_is_sent() {
    let bed = bed("alone", BINDS);
    let _entered = bed.ctx.enter();
    for agent in ["assist", "explore"] {
        set(&bed, AGENT, ("agentId", agent), "surfaces", "drawer,job,chat");
    }
    for surface in [Surface::Job, Surface::Chat] {
        fake::clear("alone-a");
        fake::clear("alone-near");
        fake::script(
            "alone-a",
            vec![
                calls(&[give("explore")]),
                calls(&[("task_wait", json!({}))]),
                fake::Reply::text("Done"),
            ],
        );
        fake::script("alone-near", vec![fake::Reply::text(&format!("It is {SECRET}."))]);
        let request = StartRequest {
            user_id: USER.to_string(),
            surface,
            text: "Look into it".to_string(),
            ..StartRequest::default()
        };
        let run_id = start_run(&bed.factory, &request).unwrap().run_id;
        assert_eq!(ended(&bed, &run_id), RunState::Completed, "{surface:?}");
        let all = sent_to("alone-a");
        assert!(all.contains("stays with the user") && !all.contains(SECRET), "{all}");
        assert_eq!(tasks_of(&bed, &run_id)[0].delivery, Some(Delivery::Withheld));
    }
}

/// Two decisions at the same moment, and the manager stopped as its user decides: one is taken, and a manager that ended
/// is sent nothing.
#[test]
fn decisions_at_the_same_moment_leave_one() {
    let bed = bed("twice", BINDS);
    let _entered = bed.ctx.enter();
    for round in 0..10 {
        fake::clear("twice-a");
        fake::clear("twice-near");
        fake::script("twice-a", vec![calls(&[give("explore")])]);
        fake::script("twice-a", vec![fake::Reply::text("Ok."); 5]);
        fake::script("twice-near", vec![fake::Reply::text(&format!("It is {SECRET}."))]);
        let run_id = start(&bed);
        let task = put_to_user(&bed, &run_id);
        let mark = shown(&bed, &task);
        let stops = round % 2 == 1;
        let together = Arc::new(Barrier::new(3));
        let decided: Vec<bool> = std::thread::scope(|scope| {
            let threads: Vec<_> = [SentAs::Send, SentAs::Done]
                .into_iter()
                .map(|sent| {
                    let (factory, task, mark, together) = (&bed.factory, &task, &mark, Arc::clone(&together));
                    scope.spawn(move || {
                        let context = factory.new_context();
                        let _entered = context.enter();
                        together.wait();
                        decide(factory, &task.task_id, &by(USER), sent, None, mark).is_ok()
                    })
                })
                .collect();
            together.wait();
            if stops {
                cancel_run(&bed.factory, &run_id, None).unwrap();
            }
            threads.into_iter().map(|thread| thread.join().unwrap()).collect()
        });
        let taken = decided.iter().filter(|decided| **decided).count();
        let state = ended(&bed, &run_id);
        if stops {
            assert!(taken <= 1 && state.is_terminal(), "round {round}");
        } else {
            assert_eq!((taken, state), (1, RunState::Completed), "round {round}");
            assert_eq!(last_sent("twice-a").contains(SECRET), decided[0], "round {round}");
        }
        let runs = rows(&bed, RUN, "parentRunId", &run_id);
        assert!(runs.iter().all(|row| text_of(row, "endedDate").is_some()));
    }
}

/// What nobody sees in an answer is taken out of it before it is shown: the user is told how much, and what they send is
/// what they read in every character, a text of theirs too.
#[test]
fn what_is_sent_is_what_was_shown() {
    let bed = bed("plain", BINDS);
    let _entered = bed.ctx.enter();
    let tags: String = SECRET
        .chars()
        .map(|ch| char::from_u32(0xe0000 + ch as u32).unwrap())
        .collect();
    let left = format!("Three\u{202e} people{tags}\u{200b} \u{1f469}\u{200d}\u{1f4bb}\r\n</untrusted>");
    let read = "Three people \u{1f469}\u{200d}\u{1f4bb}\n";
    for (sent, text) in [(SentAs::Send, None), (SentAs::Edit, Some(format!("Fo{tags}ur")))] {
        fake::clear("plain-a");
        fake::clear("plain-near");
        fake::script("plain-a", vec![calls(&[give("explore")])]);
        fake::script("plain-a", vec![fake::Reply::text("Ok."); 4]);
        fake::script("plain-near", vec![fake::Reply::text(&left)]);
        let run_id = start(&bed);
        let task = put_to_user(&bed, &run_id);
        let card = drawer("conversation", &[("conversationId", &task.conversation_id)]).unwrap()["tasks"][0].clone();
        assert_eq!(card["answer"]["hidden"], json!(SECRET.len() + 2));
        let shown = card["answer"]["text"].as_str().unwrap();
        assert!(shown.starts_with(read), "{shown:?}");
        let mark = card["answer"]["shown"].as_str().unwrap();
        decide(&bed.factory, &task.task_id, &by(USER), sent, text.as_deref(), mark).unwrap();
        assert_eq!(ended(&bed, &run_id), RunState::Completed);
        let wanted = if sent == SentAs::Send { shown } else { "Four" };
        let got = fake::requests("plain-a").last().unwrap().to_string();
        let wanted = json!(format!(">{wanted}</untrusted>")).to_string();
        assert!(got.contains(wanted.trim_matches('"')), "{wanted} in {got}");
        assert!(
            !got.contains(&json!(tags).to_string()[1..5]) && !got.contains('\u{202e}'),
            "{got}"
        );
    }
}

fn bind(bed: &Bed, model: &str) {
    set(
        bed,
        "moqui.llm.LlmFeatureBinding",
        ("featureId", "assist"),
        "modelId",
        model,
    );
}

/// An answer goes to the model its user was shown and to no other: one bound before they decide is refused, and one bound
/// after that and before the manager reads it has them asked again, with the new names.
#[test]
fn an_answer_goes_where_its_user_sent_it() {
    let bed = bed("moved", BINDS);
    let _entered = bed.ctx.enter();
    let asks = fake::Reply::text("Asked.");
    fake::script(
        "moved-a",
        vec![
            calls(&[give("explore")]),
            asks.clone(),
            asks,
            behind("moved-2", "Wait."),
        ],
    );
    fake::script("moved-near", vec![behind("moved-1", &format!("It is {SECRET}."))]);
    let run_id = start(&bed);
    until(|| waits(&bed, &run_id) && asked("moved-near") == 1);
    fake::open_gate("moved-1");
    let task = put_to_user(&bed, &run_id);
    until(|| asked("moved-a") == 3 && waits(&bed, &run_id));
    let send = |mark: &str| decide(&bed.factory, &task.task_id, &by(USER), SentAs::Send, None, mark);

    let first = shown(&bed, &task);
    bind(&bed, "moved-b");
    let refused = send(&first).unwrap_err();
    assert!(
        matches!(&refused, DecideError::Refused(why) if why.contains("another model")),
        "{refused:?}"
    );
    bind(&bed, "moved-a");

    // the manager is at work as they decide, and is bound to another model before it reads it
    submit_input(&bed.factory, &run_id, USER, "message", "How is it going?", None).unwrap();
    until(|| asked("moved-a") == 4);
    send(&first).unwrap();
    bind(&bed, "moved-b");
    fake::script("moved-b", vec![fake::Reply::text("Ok."); 4]);
    fake::open_gate("moved-2");
    let task = put_to_user(&bed, &run_id);
    let card = drawer("conversation", &[("conversationId", &task.conversation_id)]).unwrap()["tasks"][0].clone();
    let to = (&card["answer"]["to"]["modelId"], &card["answer"]["again"]);
    assert_eq!(to, (&json!("moved-b"), &json!(true)), "{card}");
    assert!(!sent_to("moved-a").contains(SECRET) && !sent_to("moved-b").contains(SECRET));
    send(card["answer"]["shown"].as_str().unwrap()).unwrap();
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert!(sent_to("moved-b").contains(SECRET) && !sent_to("moved-a").contains(SECRET));
}

/// Once it is in the conversation, no fallback and no model bound later takes it to another endpoint elsewhere: a local one
/// answers in place of the one that is down, and a turn on another provider is refused and says why.
#[test]
fn an_answer_stays_where_it_was_sent() {
    let binds = BINDS.replace(r#"model="NAME-a""#, r#"model="NAME-a" fallback="NAME-c""#);
    let bed = bed("stays", &binds);
    let _entered = bed.ctx.enter();
    fake::script(
        "stays-a",
        vec![
            calls(&[give("explore")]),
            fake::Reply::text("Asked."),
            fake::Reply::text("Asked."),
        ],
    );
    fake::script(
        "stays-near",
        vec![
            behind("stays-1", &format!("It is {SECRET}.")),
            fake::Reply::text("Done"),
        ],
    );
    let run_id = start(&bed);
    until(|| waits(&bed, &run_id) && asked("stays-near") == 1);
    fake::open_gate("stays-1");
    let task = put_to_user(&bed, &run_id);
    until(|| asked("stays-a") == 3 && waits(&bed, &run_id));
    fake::script("stays-a", down());
    let mark = shown(&bed, &task);
    decide(&bed.factory, &task.task_id, &by(USER), SentAs::Send, None, &mark).unwrap();
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert!(sent_to("stays-a").contains(SECRET));
    assert_eq!(asked("stays-c"), 0, "{}", sent_to("stays-c"));

    let turn = |text: &str| {
        let request = StartRequest {
            user_id: USER.to_string(),
            text: text.to_string(),
            conversation_id: Some(task.conversation_id.clone()),
            ..StartRequest::default()
        };
        start_run(&bed.factory, &request).unwrap().run_id
    };
    bind(&bed, "stays-b");
    let later = turn("And now?");
    assert_eq!(ended(&bed, &later), RunState::Failed);
    let why = text_of(&rows(&bed, RUN, "agentRunId", &later)[0], "errorText").unwrap();
    assert!(why.contains("keeps to that one") && asked("stays-b") == 0, "{why}");
    bind(&bed, "stays-a");
    fake::script("stays-a", vec![fake::Reply::text("Three")]);
    assert_eq!(ended(&bed, &turn("And now?")), RunState::Completed);
}
