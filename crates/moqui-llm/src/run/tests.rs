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

//! The run engine against the scripted fake provider on the in-memory database (plan 9, Runtime): a streamed answer
//! and its events, tool round trips with parallel reads, a reply cut at the output limit, the empty-reply nudge, the
//! overflow hook, cancel mid-stream and through the lease renewal, the budget pause, steering input, a question that
//! pauses, the read fence, and the leases (a stale run taken over, `UnknownOutcome`, the attempts, one active run).

use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::*;
use crate::provider::fake::{self, Step};
use crate::tools::tests::{calls, TEST_CAP};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;

/// The runs that wait on a command ([`super::waits`]).
#[path = "waits_tests.rs"]
mod waits_tests;

/// The runs that ask the user's page ([`crate::tools::page`]).
#[path = "page_tests.rs"]
mod page_tests;

/// What the model is told of a screen's tools ([`super::screen_note`]).
#[path = "screen_note_tests.rs"]
mod screen_note_tests;

const USER: &str = "run.tester";
const WAIT: Duration = Duration::from_secs(15);

struct Bed {
    ctx: ExecutionContext,
    factory: Arc<ExecutionContextFactory>,
    facade: EntityFacade,
    endpoint: String,
}

fn bed(name: &str) -> Bed {
    bed_with(name, "", "")
}

/// [`bed`] with more of the conf: `tools` (the request and service pools) and llm-facade `limits`.
fn bed_with(name: &str, tools: &str, limits: &str) -> Bed {
    bed_model(name, tools, limits, "")
}

/// [`bed_with`] with more attributes of the model (its behavior, plan 7.9).
fn bed_model(name: &str, tools: &str, limits: &str, model: &str) -> Bed {
    let endpoint = format!("run-{name}");
    let conf = format!(
        r#"<moqui-conf>{tools}<llm-facade>{limits}
            <endpoint id="{endpoint}" protocol="fake"/>
            <model id="{endpoint}" endpoint="{endpoint}" name="fake-1" context-window="32768" price-input="2" price-output="8" {model}/>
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
        &[("userId", USER), ("username", USER), ("userFullName", "Run Tester")],
    );
    grant_agent_use(&facade, USER);
    row(
        &facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "assist"),
            ("agentName", "Assist"),
            ("featureId", "assist"),
            ("surfaces", "drawer,chat,job,tui"),
        ],
    );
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

fn request(text: &str) -> StartRequest {
    StartRequest {
        user_id: USER.to_string(),
        text: text.to_string(),
        extra_caps: vec![TEST_CAP.to_string()],
        ..StartRequest::default()
    }
}

fn tool(id: &str, name: &str, arguments: Json) -> Step {
    Step::Tool {
        id: id.to_string(),
        name: name.to_string(),
        arguments: arguments.to_string(),
        pieces: 2,
    }
}

fn tools(steps: Vec<Step>) -> fake::Reply {
    let mut steps = steps;
    steps.push(Step::Finish("tool_calls".to_string()));
    fake::Reply::steps(steps)
}

fn stored(bed: &Bed, run_id: &str) -> Vec<StoredEvent> {
    events::stored_after(&bed.facade, run_id, 0, 10_000).unwrap()
}

/// The parts of `kind` of a conversation's messages, as the clients read them.
fn history_parts(bed: &Bed, conversation_id: &str, kind: &str) -> Vec<Json> {
    let rows = |entity: &str, field: &str, id: &str, order: &str| {
        let find = bed.facade.find(entity).unwrap().eq(field, Value::string(id));
        find.order_by(order, false).list().unwrap().values().to_vec()
    };
    rows(MESSAGE, "conversationId", conversation_id, "messageSeq")
        .iter()
        .flat_map(|message| {
            rows(
                PART,
                "agentMessageId",
                &text_of(message, "agentMessageId").unwrap(),
                "partSeq",
            )
        })
        .map(|part| crate::assist::read::part_json(&part, &HashMap::new(), &HashMap::new(), &[]))
        .filter(|part| part["kind"] == kind)
        .collect()
}

fn types(events: &[StoredEvent]) -> Vec<&str> {
    events.iter().map(|event| event.event_type.as_str()).collect()
}

fn run_row(bed: &Bed, run_id: &str) -> moqui_core::entity::EntityValue {
    bed.facade
        .find(RUN)
        .unwrap()
        .eq("agentRunId", Value::string(run_id))
        .one()
        .unwrap()
        .unwrap()
}

fn call_statuses(bed: &Bed, run_id: &str) -> Vec<(String, String)> {
    bed.facade
        .find(TOOL_CALL)
        .unwrap()
        .eq("agentRunId", Value::string(run_id))
        .order_by("toolCallId", false)
        .list()
        .unwrap()
        .values()
        .iter()
        .map(|row| {
            (
                text_of(row, "toolName").unwrap_or_default(),
                text_of(row, "statusId").unwrap_or_default(),
            )
        })
        .collect()
}

fn roles(request: &Json) -> Vec<String> {
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["role"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn a_run_streams_its_answer_as_numbered_events_and_completes() {
    let bed = bed("stream");
    let _entered = bed.ctx.enter();
    let answer = "Hello there. ".repeat(50);
    fake::script(&bed.endpoint, vec![fake::Reply::text(&answer)]);
    let started = start_run(&bed.factory, &request("Say hello")).unwrap();
    assert_eq!(started.state, RunState::Submitted);
    assert!(!started.queued);
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );

    let events = stored(&bed, &started.run_id);
    let seqs: Vec<i64> = events.iter().map(|event| event.seq).collect();
    assert_eq!(
        seqs,
        (1..=i64::try_from(events.len()).unwrap()).collect::<Vec<_>>(),
        "numbered from 1 with no gap"
    );
    let kinds = types(&events);
    assert_eq!(kinds.first(), Some(&"run.state"));
    assert_eq!(kinds.last(), Some(&"run.done"));
    for kind in ["message.start", "text.chunk", "part.done", "usage"] {
        assert!(kinds.contains(&kind), "{kind} in {kinds:?}");
    }
    // the chunks are the answer, each at its offset, at most 512 characters a chunk past the first delta
    let chunks: Vec<&StoredEvent> = events.iter().filter(|event| event.event_type == "text.chunk").collect();
    assert!(
        chunks.len() >= 2,
        "{} characters in {} chunks",
        answer.len(),
        chunks.len()
    );
    let mut text = String::new();
    for chunk in &chunks {
        assert_eq!(chunk.payload["offset"].as_u64().unwrap() as usize, text.chars().count());
        text.push_str(chunk.payload["text"].as_str().unwrap());
    }
    assert_eq!(text, answer);
    let done = events.iter().find(|event| event.event_type == "part.done").unwrap();
    assert_eq!(
        done.payload["length"].as_u64().unwrap() as usize,
        answer.chars().count()
    );

    // the live deltas went to the hub with their offsets, the stored events after them
    let hub = engine(&bed.factory).hub();
    let live = hub.wait(&started.run_id, None, Duration::ZERO);
    let deltas: Vec<&hub::HubEvent> = live
        .iter()
        .map(|event| &**event)
        .filter(|event| event.event_type == "text.delta")
        .collect();
    assert!(!deltas.is_empty());
    assert!(deltas
        .iter()
        .all(|event| event.seq.is_none() && event.payload.get("offset").is_some()));
    assert_eq!(hub.last_seq(&started.run_id), *seqs.last().unwrap());

    let run = run_row(&bed, &started.run_id);
    assert_eq!(text_of(&run, "statusId").as_deref(), Some("AgrCompleted"));
    assert!(text_of(&run, "leaseOwner").is_none());
    assert_eq!(int_of(&run, "stepCount"), Some(1));
    assert!(text_of(&run, "resultJson").unwrap().contains("Hello there."));
    let conversation = bed
        .facade
        .find(CONVERSATION)
        .unwrap()
        .eq("conversationId", Value::string(&started.conversation_id))
        .one()
        .unwrap()
        .unwrap();
    assert!(text_of(&conversation, "activeRunId").is_none());
    assert!(text_of(&conversation, "systemText").is_some_and(|text| text.contains("Run Tester")));
    let step = bed
        .facade
        .find("moqui.agent.AgentRunStep")
        .unwrap()
        .eq("agentRunId", Value::string(&started.run_id))
        .one()
        .unwrap()
        .unwrap();
    let call = bed
        .facade
        .find("moqui.llm.LlmCall")
        .unwrap()
        .eq("callId", Value::string(text_of(&step, "callId").unwrap()))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&call, "agentRunId").as_deref(), Some(started.run_id.as_str()));
    // the same request again is the same run
    let again = start_run(
        &bed.factory,
        &StartRequest {
            client_request_id: Some("req-1".to_string()),
            ..request("once")
        },
    )
    .unwrap();
    wait_for(&bed.factory, &again.run_id, WAIT).unwrap();
    let repeated = start_run(
        &bed.factory,
        &StartRequest {
            client_request_id: Some("req-1".to_string()),
            ..request("once")
        },
    )
    .unwrap();
    assert!(repeated.existing && repeated.run_id == again.run_id);
}

#[test]
fn tool_calls_run_in_model_order_with_independent_reads_in_parallel() {
    // the in-memory pool (8, 2 reserve) with one request worker (2) and 2 streamed download reads leaves 2
    // connections: one agent worker and one more read beside its own
    let bed = bed_with(
        "tools",
        r#"<tools request-pool-max="1" worker-pool-max="0"/>
            <webapp-list><webapp name="webroot" transfer-workers="2"/></webapp-list>"#,
        r#"<limits max-concurrent-runs="1"/>"#,
    );
    let _entered = bed.ctx.enter();
    assert_eq!(engine(&bed.factory).parallel_reads(), 2);
    // with the default request and service workers there is no room, and reads run one at a time
    assert_eq!(engine(&self::bed("tools-small").factory).parallel_reads(), 1);
    fake::script(
        &bed.endpoint,
        vec![
            tools(vec![
                tool("c1", "test_read", json!({"key": "par-a", "waitMs": 400})),
                tool("c2", "test_read", json!({"key": "par-b", "waitMs": 400})),
                tool("c3", "test_write", json!({"key": "par-w"})),
                tool("c4", "no_such_tool", json!({})),
            ]),
            fake::Reply::text("All done."),
        ],
    );
    let started = start_run(&bed.factory, &request("Read and write")).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    let (a, b) = (calls("par-a"), calls("par-b"));
    assert_eq!((a.len(), b.len(), calls("par-w").len()), (1, 1, 1));
    assert!(a[0].0 < b[0].1 && b[0].0 < a[0].1, "the two reads overlapped");
    assert!(
        calls("par-w")[0].0 >= a[0].1.max(b[0].1),
        "the write ran after the reads"
    );
    assert_eq!(
        call_statuses(&bed, &started.run_id),
        [
            ("test_read".to_string(), "AgtcDone".to_string()),
            ("test_read".to_string(), "AgtcDone".to_string()),
            ("test_write".to_string(), "AgtcDone".to_string()),
            ("no_such_tool".to_string(), "AgtcFailed".to_string()),
        ]
    );
    let sent = fake::requests(&bed.endpoint);
    assert_eq!(sent.len(), 2);
    assert_eq!(roles(&sent[1]), ["user", "assistant", "tool", "tool", "tool", "tool"]);
    let results: Vec<&str> = sent[1]["messages"].as_array().unwrap()[2..]
        .iter()
        .map(|message| message["tool_call_id"].as_str().unwrap())
        .collect();
    assert_eq!(results, ["c1", "c2", "c3", "c4"], "results in model order");
    assert!(sent[1]["messages"][5]["text"]
        .as_str()
        .unwrap()
        .contains("There is no tool named no_such_tool"));
    let all = stored(&bed, &started.run_id);
    let kinds = types(&all)
        .into_iter()
        .filter(|kind| kind.starts_with("tool."))
        .collect::<Vec<_>>();
    assert_eq!(kinds.iter().filter(|kind| **kind == "tool.call").count(), 4);
    // the line a tool gives its call is in the start event and in the history; the others have none
    let called = all.iter().find(|event| event.event_type == "tool.call").unwrap();
    assert_eq!(called.payload["title"], "test_read · par-a");
    assert_eq!(
        history_parts(&bed, &started.conversation_id, "tool-call")
            .iter()
            .map(|part| part["title"].as_str())
            .collect::<Vec<_>>(),
        [Some("test_read · par-a"), Some("test_read · par-b"), None, None]
    );
    // so is the short result of one that gives it; its output line while it worked went out live and is not kept
    let ended = all.iter().find(|event| event.event_type == "tool.result").unwrap();
    assert_eq!(ended.payload["brief"], "1 key");
    let results = history_parts(&bed, &started.conversation_id, "tool-result");
    assert_eq!(
        (&results[0]["brief"], &results[2]["brief"]),
        (&json!("1 key"), &Json::Null)
    );
    let live = engine(&bed.factory).hub().wait(&started.run_id, None, Duration::ZERO);
    assert!(live
        .iter()
        .any(|event| event.event_type == "tool.output" && event.payload["line"] == "reading par-a"));
    assert!(!types(&all).contains(&"tool.output"));
    assert_eq!(kinds.iter().filter(|kind| **kind == "tool.result").count(), 4);
    assert_eq!(int_of(&run_row(&bed, &started.run_id), "toolCallCount"), Some(3));
}

#[test]
fn a_reply_cut_at_the_limit_keeps_its_complete_calls_and_drops_the_cut_one() {
    let bed = bed("length");
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![
            fake::Reply::steps(vec![
                tool("l1", "test_read", json!({"key": "len-a"})),
                Step::Tool {
                    id: "l2".to_string(),
                    name: "test_read".to_string(),
                    arguments: "{\"key\": \"len-b".to_string(),
                    pieces: 1,
                },
                Step::Finish("length".to_string()),
            ]),
            fake::Reply::text("Read one."),
        ],
    );
    let started = start_run(&bed.factory, &request("Read two")).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    assert_eq!((calls("len-a").len(), calls("len-b").len()), (1, 0));
    assert_eq!(call_statuses(&bed, &started.run_id).len(), 1);
    assert_eq!(
        fake::requests(&bed.endpoint).len(),
        2,
        "no re-ask: a complete call was kept"
    );
}

#[test]
fn an_empty_reply_is_nudged_once_and_an_overflow_goes_to_the_compaction_hook() {
    let bed = bed("nudge");
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![
            fake::Reply::steps(vec![Step::Finish("stop".to_string())]),
            fake::Reply::text("Here it is."),
        ],
    );
    let first = start_run(&bed.factory, &request("Answer me")).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &first.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    let sent = fake::requests(&bed.endpoint);
    assert_eq!(sent.len(), 2);
    assert!(sent[1].to_string().contains("Your last reply was empty"));
    assert!(text_of(&run_row(&bed, &first.run_id), "resultJson")
        .unwrap()
        .contains("Here it is."));

    // three more turns, then an overflow: the provider's word compacts at once, and with no tool results to digest the
    // turns before the last three user messages are summarized on the agent's model
    let mut conversation = first.conversation_id.clone();
    for n in 0..3 {
        fake::script(&bed.endpoint, vec![fake::Reply::text(&format!("Answer {n}."))]);
        let next = start_run(
            &bed.factory,
            &StartRequest {
                conversation_id: Some(conversation.clone()),
                ..request(&format!("Question {n}"))
            },
        )
        .unwrap();
        assert_eq!(wait_for(&bed.factory, &next.run_id, WAIT).unwrap(), RunState::Completed);
        conversation = next.conversation_id;
    }
    fake::script(
        &bed.endpoint,
        vec![
            fake::Reply::steps(vec![Step::Finish("context_overflow".to_string())]),
            fake::Reply::text("Goals: answer the questions.\nDone: Answer me, Question 0."),
            fake::Reply::text("Shorter."),
        ],
    );
    let second = start_run(
        &bed.factory,
        &StartRequest {
            conversation_id: Some(conversation.clone()),
            ..request("And again")
        },
    )
    .unwrap();
    assert_eq!(
        wait_for(&bed.factory, &second.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    let sent = fake::requests(&bed.endpoint);
    let last = sent.last().unwrap();
    assert_eq!(roles(last), ["user", "assistant", "user", "assistant", "user"]);
    let first_text = last["messages"][0]["text"].as_str().unwrap();
    assert!(
        first_text.starts_with(crate::window::SUMMARY_NOTE)
            && first_text.contains("<untrusted from=\"summary\">\nGoals: answer the questions."),
        "{first_text}"
    );
    assert!(
        first_text.contains("Question 1"),
        "the summary leads the oldest kept turn: {first_text}"
    );
    // the summary call had summary.md as its system text and the dropped turns as its message
    let summary_call = &sent[sent.len() - 2];
    assert!(summary_call["system"]
        .as_str()
        .unwrap()
        .contains("You keep the memory of a conversation"));
    assert!(summary_call["messages"][0]["text"]
        .as_str()
        .unwrap()
        .contains("user: Answer me"));
    let compaction = stored(&bed, &second.run_id)
        .into_iter()
        .find(|event| event.event_type == "compaction")
        .unwrap();
    assert_eq!(compaction.payload["stages"], json!(["summary"]));
    let conversation_row = bed
        .facade
        .find(CONVERSATION)
        .unwrap()
        .eq("conversationId", Value::string(&conversation))
        .one()
        .unwrap()
        .unwrap();
    assert!(text_of(&conversation_row, "compactionSummary")
        .unwrap()
        .contains("Goals: answer the questions."));
    // the next turn sends the compacted history again, byte for byte, and appends to it
    fake::script(&bed.endpoint, vec![fake::Reply::text("Again.")]);
    let third = start_run(
        &bed.factory,
        &StartRequest {
            conversation_id: Some(conversation),
            ..request("Once more")
        },
    )
    .unwrap();
    assert_eq!(
        wait_for(&bed.factory, &third.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    let after = fake::requests(&bed.endpoint);
    let next = after.last().unwrap();
    assert_eq!(
        next["messages"].as_array().unwrap()[..5],
        last["messages"].as_array().unwrap()[..]
    );
    // every run sent the conversation's frozen prefix, byte for byte
    assert!(after
        .iter()
        .filter(|body| body["cache_key"].is_string())
        .all(|body| body["system"] == sent[0]["system"] && body["tools"] == sent[0]["tools"]));
}

/// Wait until the run streamed `text`, which comes in pieces.
fn streams(bed: &Bed, run_id: &str, text: &str) {
    let (hub, deadline) = (engine(&bed.factory).hub(), Instant::now() + WAIT);
    let (mut cursor, mut streamed) = (None, String::new());
    while streamed != text {
        assert!(Instant::now() < deadline, "it streams {streamed:?}");
        for event in hub.wait(run_id, cursor, Duration::from_millis(100)) {
            cursor = Some(event.index);
            if event.event_type == "text.delta" {
                streamed.push_str(event.payload["text"].as_str().unwrap_or_default());
            }
        }
    }
}

#[test]
fn a_cancel_mid_stream_stops_the_run_and_keeps_the_partial_answer() {
    let bed = bed("cancel");
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![fake::Reply::steps(vec![
            Step::Text("Partial answer".to_string()),
            Step::Delay(8000),
            Step::Text(" never sent".to_string()),
            Step::Finish("stop".to_string()),
        ])],
    );
    let started = start_run(&bed.factory, &request("Talk slowly")).unwrap();
    streams(&bed, &started.run_id, "Partial answer");
    let asked = Instant::now();
    cancel_run(&bed.factory, &started.run_id, Some(USER)).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Canceled
    );
    assert!(asked.elapsed() < Duration::from_secs(4), "{:?}", asked.elapsed());
    let (history, _) = step::load_history(&bed.facade, &started.conversation_id).unwrap();
    assert_eq!(history.last().unwrap().text, "Partial answer");
    // another user cannot cancel it
    assert!(cancel_run(&bed.factory, &started.run_id, Some("someone.else")).is_err());
}

#[test]
fn a_cancel_from_another_node_reaches_the_run_through_the_lease_renewal() {
    let bed = bed("renewal");
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![fake::Reply::steps(vec![
            Step::Text("Working on it".to_string()),
            Step::Delay(8000),
            Step::Finish("stop".to_string()),
        ])],
    );
    let started = start_run(&bed.factory, &request("Take your time")).unwrap();
    streams(&bed, &started.run_id, "Working on it");
    // another node sets the flag in the database; this node's token knows nothing yet
    bed.facade
        .find(RUN)
        .unwrap()
        .eq("agentRunId", Value::string(&started.run_id))
        .update_all([("cancelRequested".to_string(), Value::string("Y"))])
        .unwrap();
    let renewal = lease::renew(&bed.factory).unwrap();
    assert_eq!(renewal.canceled, std::slice::from_ref(&started.run_id));
    assert!(renewal.renewed >= 1);
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Canceled
    );
}

#[test]
fn an_interactive_run_pauses_at_its_budget_and_a_background_one_fails() {
    let bed = bed("budget");
    let _entered = bed.ctx.enter();
    let script = || {
        vec![
            tools(vec![tool("b1", "test_read", json!({"key": "budget"}))]),
            fake::Reply::text("Finished after the continue."),
        ]
    };
    fake::script(&bed.endpoint, script());
    let limited = |surface| StartRequest {
        surface,
        limits: RunLimits {
            max_steps: Some(1),
            ..RunLimits::default()
        },
        ..request("Use one step")
    };
    let started = start_run(&bed.factory, &limited(Surface::Drawer)).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::InputRequired
    );
    let run = load_run(&bed.facade, &started.run_id).unwrap().unwrap();
    assert_eq!(run.pause_kind, Some(PauseKind::Budget));
    let question = bed
        .facade
        .find(QUESTION)
        .unwrap()
        .eq("questionId", Value::string(run.pause_ref.clone().unwrap()))
        .one()
        .unwrap()
        .unwrap();
    assert!(text_of(&question, "questionText").unwrap().contains("limit of 1 turns"));
    assert!(types(&stored(&bed, &started.run_id)).contains(&"question.asked"));
    assert!(
        text_of(&run_row(&bed, &started.run_id), "leaseOwner").is_none(),
        "a paused run holds no lease"
    );

    submit_input(&bed.factory, &started.run_id, USER, "answer", "continue", None).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    assert!(int_of(&run_row(&bed, &started.run_id), "maxSteps").unwrap() > 1);

    fake::script(&bed.endpoint, script());
    let job = start_run(&bed.factory, &limited(Surface::Job)).unwrap();
    assert_eq!(wait_for(&bed.factory, &job.run_id, WAIT).unwrap(), RunState::Failed);
    assert_eq!(
        text_of(&run_row(&bed, &job.run_id), "errorCode").as_deref(),
        Some("budget_exhausted")
    );
}

/// A call the quota has no room for ends the run with what is left and where the limit is set, and leaves no empty
/// message: the conversation goes on once there is room, one that has an empty message from before included.
#[test]
fn a_call_over_the_quota_says_which_limit_and_leaves_the_conversation_usable() {
    let bed = bed_model(
        "quota-stop",
        "",
        r#"<limits user-daily-cost="0.1"/>"#,
        r#"max-output="1000""#,
    );
    let _entered = bed.ctx.enter();
    // 11800 output tokens at 8 per million are 0.0944, and the next call's 1000 may cost 0.008 with its prompt besides
    fake::script(
        &bed.endpoint,
        vec![fake::Reply::steps(vec![
            tool("q1", "test_read", json!({"key": "quota"})),
            Step::Usage(crate::usage::Usage {
                output: 11_800,
                ..crate::usage::Usage::default()
            }),
            Step::Finish("tool_calls".to_string()),
        ])],
    );
    let started = start_run(&bed.factory, &request("Read it")).unwrap();
    assert_eq!(wait_for(&bed.factory, &started.run_id, WAIT).unwrap(), RunState::Failed);
    let run = run_row(&bed, &started.run_id);
    assert_eq!(text_of(&run, "errorCode").as_deref(), Some("budget_exhausted"));
    let error = text_of(&run, "errorText").unwrap();
    assert!(
        error.contains("the cost quota of 0.1 today has 0.0056 left, and this call may cost 0.0")
            && error.ends_with("(conf llm-facade/limits@user-daily-cost)"),
        "{error}"
    );
    let messages = || {
        bed.facade
            .find(MESSAGE)
            .unwrap()
            .eq("conversationId", Value::string(&started.conversation_id))
            .count()
            .unwrap()
    };
    assert_eq!(messages(), 3, "the user's, the call's and its result");

    // an empty message stored before this was fixed, then room
    row(
        &bed.facade,
        MESSAGE,
        &[
            ("agentMessageId", "quota-stop-empty"),
            ("conversationId", &started.conversation_id),
            ("messageSeq", "4"),
            ("role", "assistant"),
        ],
    );
    row(
        &bed.facade,
        "moqui.llm.LlmQuota",
        &[("quotaId", "QUOTA_STOP"), ("userId", USER), ("maxCost", "5")],
    );
    fake::script(&bed.endpoint, vec![fake::Reply::text("Going on.")]);
    let next = start_run(
        &bed.factory,
        &StartRequest {
            conversation_id: Some(started.conversation_id.clone()),
            ..request("Go on")
        },
    )
    .unwrap();
    assert_eq!(wait_for(&bed.factory, &next.run_id, WAIT).unwrap(), RunState::Completed);
    let sent = fake::requests(&bed.endpoint);
    assert_eq!(roles(sent.last().unwrap()), ["user", "assistant", "tool", "user"]);
}

/// A run's step reserves what its last call left in the provider's cache as a cache read, so the reserve of a long
/// conversation's next call is near what it costs and not its whole prompt's price.
#[test]
fn a_steps_reserve_counts_what_the_last_step_left_in_the_cache() {
    let bed = bed_model("cached-reserve", "", "", r#"max-output="100""#);
    let _entered = bed.ctx.enter();
    let gated = |gate: &str, step: Step, finish: &str| {
        fake::Reply::steps(vec![
            Step::Gate(gate.to_string()),
            step,
            Step::Finish(finish.to_string()),
        ])
    };
    fake::script(
        &bed.endpoint,
        vec![
            tools(vec![tool("r1", "test_read", json!({"key": "one"}))]),
            gated(
                "cached-reserve-2",
                tool("r2", "test_read", json!({"key": "two"})),
                "tool_calls",
            ),
            gated("cached-reserve-3", Step::Text("Done.".to_string()), "stop"),
        ],
    );
    let started = start_run(&bed.factory, &request("Read both")).unwrap();
    // the tokens the call in flight holds, once `calls` requests were sent
    let reserved = |calls: usize| {
        wait_until("the call is in flight", || fake::requests(&bed.endpoint).len() == calls);
        let rows = bed
            .facade
            .find("moqui.llm.LlmQuotaReservation")
            .unwrap()
            .eq("userId", Value::string(USER))
            .list()
            .unwrap();
        assert_eq!(rows.len(), 1);
        int_of(&rows.values()[0], "tokens").unwrap()
    };
    // the first call read nothing from the cache, so the second reserves its whole prompt; the second read the prefix
    let second = reserved(2);
    fake::open_gate("cached-reserve-2");
    let third = reserved(3);
    fake::open_gate("cached-reserve-3");
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    assert!(third * 2 < second, "{third} of {second}");
}

/// A standard model's tool calls follow the run's step cap: two calls in the first step reach a cap of two, so the drawer
/// run asks to go on before its next step, and Continue raises the steps (and so the calls) it may take.
#[test]
fn a_standard_models_tool_calls_follow_the_turns_and_pause_with_continue() {
    let bed = bed("turns");
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![
            tools(vec![
                tool("t1", "test_read", json!({"key": "one"})),
                tool("t2", "test_read", json!({"key": "two"})),
            ]),
            fake::Reply::text("Both read."),
        ],
    );
    let started = start_run(
        &bed.factory,
        &StartRequest {
            surface: Surface::Drawer,
            limits: RunLimits {
                max_steps: Some(2),
                ..RunLimits::default()
            },
            ..request("Read two keys")
        },
    )
    .unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::InputRequired
    );
    let run = load_run(&bed.facade, &started.run_id).unwrap().unwrap();
    assert_eq!(run.pause_kind, Some(PauseKind::Budget));
    assert_eq!(run.step_count, 1, "paused at its tool calls, not its steps");
    let question = bed
        .facade
        .find(QUESTION)
        .unwrap()
        .eq("questionId", Value::string(run.pause_ref.clone().unwrap()))
        .one()
        .unwrap()
        .unwrap();
    assert!(text_of(&question, "questionText").unwrap().contains("limit of 2 turns"));

    submit_input(&bed.factory, &started.run_id, USER, "answer", "continue", None).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    // Continue adds the run's base turns (the conf's 100; the 2 asked for was a lowering of it)
    assert_eq!(int_of(&run_row(&bed, &started.run_id), "maxSteps"), Some(102));
}

/// The user's Turns allowed replaces the agent's (or the conf's) step cap on the drawer, up to `limits@user-max-steps`;
/// a job run keeps the conf's.
#[test]
fn the_users_turns_set_a_drawer_runs_steps_up_to_the_ceiling() {
    let bed = bed_with("user-turns", "", r#"<limits user-max-steps="300"/>"#);
    let _entered = bed.ctx.enter();
    let set = |turns: &str| {
        let mut row = bed.facade.make_value("moqui.security.UserPreference").unwrap();
        row.set("userId", Value::string(USER));
        row.set("preferenceKey", Value::string(crate::turns::PREFERENCE));
        row.set("preferenceValue", Value::string(turns));
        row.create_or_update(&bed.facade).unwrap();
    };
    let steps_of = |surface| {
        fake::script(&bed.endpoint, vec![fake::Reply::text("Done.")]);
        let started = start_run(
            &bed.factory,
            &StartRequest {
                surface,
                ..request("Hello")
            },
        )
        .unwrap();
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap();
        int_of(&run_row(&bed, &started.run_id), "maxSteps")
    };
    assert_eq!(steps_of(Surface::Drawer), Some(100), "the conf's");
    set("250");
    assert_eq!(steps_of(Surface::Drawer), Some(250));
    assert_eq!(steps_of(Surface::Job), Some(100), "only the user's own surfaces");
    set("1000");
    assert_eq!(steps_of(Surface::Drawer), Some(300), "lowered to the ceiling");
}

#[test]
fn a_message_sent_while_a_run_works_is_folded_in_at_its_next_step() {
    let bed = bed("steer");
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![
            tools(vec![tool("s1", "test_read", json!({"key": "steer", "waitMs": 800}))]),
            fake::Reply::text("Both checked."),
        ],
    );
    let first = start_run(&bed.factory, &request("Check A")).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let steering = start_run(
        &bed.factory,
        &StartRequest {
            conversation_id: Some(first.conversation_id.clone()),
            ..request("Also check B")
        },
    )
    .unwrap();
    assert!(steering.queued);
    assert_eq!(steering.run_id, first.run_id);
    assert_eq!(
        wait_for(&bed.factory, &first.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    let sent = fake::requests(&bed.endpoint);
    assert_eq!(roles(&sent[1]), ["user", "assistant", "tool", "user"]);
    assert_eq!(sent[1]["messages"][3]["text"], "Also check B");
    assert!(types(&stored(&bed, &first.run_id)).contains(&"input.folded"));
}

#[test]
fn a_tool_that_asks_pauses_the_run_and_the_answer_resumes_it() {
    let bed = bed("ask");
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![
            tools(vec![
                tool("a1", "test_ask", json!({"key": "color"})),
                tool("a2", "test_read", json!({"key": "after-ask"})),
            ]),
            fake::Reply::text("Blue it is."),
        ],
    );
    let started = start_run(&bed.factory, &request("Ask me")).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::InputRequired
    );
    let run = load_run(&bed.facade, &started.run_id).unwrap().unwrap();
    assert_eq!(
        (run.pause_kind, run.pause_ref.as_deref()),
        (Some(PauseKind::Question), Some("color"))
    );
    assert!(calls("after-ask").is_empty(), "the call after the paused one waits");
    submit_input(&bed.factory, &started.run_id, USER, "answer", "blue", None).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    assert_eq!(calls("after-ask").len(), 1);
    let sent = fake::requests(&bed.endpoint);
    assert_eq!(sent[1]["messages"][2]["text"], "The user answered: blue");
}

#[test]
fn a_read_tool_that_writes_is_stopped_by_the_fence() {
    let bed = bed("fence");
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![
            tools(vec![tool("f1", "test_sneaky", json!({"key": "SNEAKY_ENUM"}))]),
            fake::Reply::text("Hm."),
        ],
    );
    let started = start_run(&bed.factory, &request("Look")).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    assert_eq!(
        call_statuses(&bed, &started.run_id),
        [("test_sneaky".to_string(), "AgtcFailed".to_string())]
    );
    let sent = fake::requests(&bed.endpoint);
    let result = sent[1]["messages"][2]["text"].as_str().unwrap();
    assert!(
        result.contains("read tool") && result.contains("moqui.basic.Enumeration"),
        "{result}"
    );
    let written = bed
        .facade
        .find("moqui.basic.Enumeration")
        .unwrap()
        .eq("enumId", Value::string("SNEAKY_ENUM"))
        .one()
        .unwrap();
    assert!(written.is_none());
}

/// A run another node was working when it stopped: Working, its lease lapsed, two calls left running and one waiting.
fn stranded(bed: &Bed, attempt: &str, keys: [&str; 3]) -> (String, [String; 3]) {
    let facade = &bed.facade;
    let conversation_id = format!("conv-{}", keys[0]);
    let run_id = format!("run-{}", keys[0]);
    let past = stamp(now_millis() - 5_000);
    row(
        facade,
        CONVERSATION,
        &[
            ("conversationId", &conversation_id),
            ("userId", USER),
            ("agentId", "assist"),
            ("statusId", "AgcActive"),
            ("activeRunId", &run_id),
            ("lastMessageSeq", "0"),
        ],
    );
    let caps = crate::tools::ClientCaps::for_surface(Surface::Drawer)
        .with([TEST_CAP])
        .to_text();
    row(
        facade,
        RUN,
        &[
            ("agentRunId", &run_id),
            ("conversationId", &conversation_id),
            ("agentId", "assist"),
            ("userId", USER),
            ("surfaceEnumId", "AgsfDrawer"),
            ("capsText", &caps),
            ("statusId", "AgrWorking"),
            ("leaseOwner", "gone-node"),
            ("attempt", attempt),
            ("stepCount", "1"),
            ("maxSteps", "10"),
            ("lastEventSeq", "0"),
        ],
    );
    let mut run = facade
        .find(RUN)
        .unwrap()
        .eq("agentRunId", Value::string(&run_id))
        .one()
        .unwrap()
        .unwrap();
    run.set("leaseExpireDate", past);
    run.update(facade).unwrap();
    step::append_message(
        facade,
        &conversation_id,
        Some(&run_id),
        "user",
        Some(USER),
        None,
        &[step::Part::text("Do three things")],
        None,
        None,
    )
    .unwrap();
    let specs = [
        ("test_read", keys[0], "AgtcRunning"),
        ("test_write", keys[1], "AgtcRunning"),
        ("test_read", keys[2], "AgtcPending"),
    ];
    let mut ids = Vec::new();
    let mut parts = Vec::new();
    for (index, (name, key, status)) in specs.iter().enumerate() {
        let id = format!("tc-{key}");
        let arguments = json!({"key": key});
        row(
            facade,
            TOOL_CALL,
            &[
                ("toolCallId", &id),
                ("providerCallId", &format!("p{index}")),
                ("agentRunId", &run_id),
                ("stepSeq", "1"),
                ("toolName", name),
                ("argumentsJson", &arguments.to_string()),
                ("statusId", status),
            ],
        );
        parts.push(step::Part {
            kind: "AgpkToolCall",
            data: Some(json!({"id": format!("p{index}"), "name": name, "arguments": arguments})),
            tool_call_id: Some(id.clone()),
            ..step::Part::default()
        });
        ids.push(id);
    }
    step::append_message(
        facade,
        &conversation_id,
        Some(&run_id),
        "assistant",
        None,
        None,
        &parts,
        None,
        None,
    )
    .unwrap();
    (run_id, [ids[0].clone(), ids[1].clone(), ids[2].clone()])
}

#[test]
fn a_stale_run_is_taken_over_and_a_write_left_running_is_an_unknown_outcome() {
    let bed = bed("stale");
    let _entered = bed.ctx.enter();
    fake::script(&bed.endpoint, vec![fake::Reply::text("Checked what happened.")]);
    let (run_id, [read, write, next]) = stranded(&bed, "1", ["uo-read", "uo-write", "uo-next"]);
    // a run whose lease another node still holds is left alone
    row(
        &bed.facade,
        RUN,
        &[
            ("agentRunId", "run-held"),
            ("userId", USER),
            ("agentId", "assist"),
            ("statusId", "AgrWorking"),
            ("leaseOwner", "live-node"),
        ],
    );
    let mut held = run_row(&bed, "run-held");
    held.set("leaseExpireDate", stamp(now_millis() + 60_000));
    held.update(&bed.facade).unwrap();

    assert_eq!(lease::sweep(&bed.factory).unwrap(), 1);
    assert_eq!(wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert_eq!(
        (calls("uo-read").len(), calls("uo-write").len(), calls("uo-next").len()),
        (1, 0, 1)
    );
    let status = |id: &str| {
        text_of(
            &bed.facade
                .find(TOOL_CALL)
                .unwrap()
                .eq("toolCallId", Value::string(id))
                .one()
                .unwrap()
                .unwrap(),
            "statusId",
        )
        .unwrap()
    };
    assert_eq!(
        (status(&read).as_str(), status(&write).as_str(), status(&next).as_str()),
        ("AgtcDone", "AgtcUnknownOutcome", "AgtcDone")
    );
    let sent = fake::requests(&bed.endpoint);
    assert!(sent[0]["messages"][3]["text"]
        .as_str()
        .unwrap()
        .contains("outcome of this test_write call is unknown"));
    assert_eq!(int_of(&run_row(&bed, &run_id), "attempt"), Some(2));
    assert_eq!(
        text_of(&run_row(&bed, "run-held"), "leaseOwner").as_deref(),
        Some("live-node")
    );
}

/// A read's call that acts (the dev tools' `terminal` typing a line) is never repeated by a takeover: the model is told
/// it may have run.
#[test]
fn a_read_call_that_acts_is_not_run_again_by_a_takeover() {
    let bed = bed("once");
    let _entered = bed.ctx.enter();
    fake::script(&bed.endpoint, vec![fake::Reply::text("Checked what happened.")]);
    let (run_id, _) = stranded(&bed, "1", ["once-read", "once-write", "oc-next"]);
    assert_eq!(lease::sweep(&bed.factory).unwrap(), 1);
    assert_eq!(wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert_eq!((calls("once-read").len(), calls("oc-next").len()), (0, 1));
    assert!(fake::requests(&bed.endpoint)[0]["messages"][2]["text"]
        .as_str()
        .unwrap()
        .contains("outcome of this test_read call is unknown"));
}

#[test]
fn a_run_past_its_attempts_fails_and_a_lease_is_held_by_one_node() {
    let bed = bed("attempts");
    let _entered = bed.ctx.enter();
    let (run_id, _) = stranded(&bed, "3", ["at-read", "at-write", "at-next"]);
    assert_eq!(lease::sweep(&bed.factory).unwrap(), 1);
    let run = run_row(&bed, &run_id);
    assert_eq!(text_of(&run, "statusId").as_deref(), Some("AgrFailed"));
    assert_eq!(text_of(&run, "errorCode").as_deref(), Some("recovery_exhausted"));
    // its calls were closed, so the conversation's history has a result for each
    let (history, _) = step::load_history(&bed.facade, "conv-at-read").unwrap();
    assert_eq!(
        history
            .iter()
            .filter(|message| message.role == crate::provider::Role::Tool)
            .count(),
        3
    );
    assert!(calls("at-read").is_empty() && calls("at-write").is_empty());

    row(
        &bed.facade,
        RUN,
        &[
            ("agentRunId", "run-lease"),
            ("userId", USER),
            ("statusId", "AgrWorking"),
        ],
    );
    assert!(lease::claim(&bed.facade, "run-lease", "node-a", 60_000).unwrap());
    assert!(
        lease::claim(&bed.facade, "run-lease", "node-a", 60_000).unwrap(),
        "a renewal"
    );
    assert!(!lease::claim(&bed.facade, "run-lease", "node-b", 60_000).unwrap());
    lease::release(&bed.facade, "run-lease", "node-a").unwrap();
    assert!(lease::claim(&bed.facade, "run-lease", "node-b", 60_000).unwrap());
}

#[test]
fn a_conversation_has_one_active_run() {
    let bed = bed("active");
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        CONVERSATION,
        &[("conversationId", "conv-one"), ("userId", USER)],
    );
    assert!(take_active(&bed.facade, "conv-one", "run-1").unwrap());
    assert!(
        take_active(&bed.facade, "conv-one", "run-1").unwrap(),
        "the run that has it"
    );
    assert!(!take_active(&bed.facade, "conv-one", "run-2").unwrap());
    clear_active(&bed.facade, "conv-one", "run-2").unwrap();
    assert!(
        !take_active(&bed.facade, "conv-one", "run-2").unwrap(),
        "only the run that has it clears it"
    );
    clear_active(&bed.facade, "conv-one", "run-1").unwrap();
    assert!(take_active(&bed.facade, "conv-one", "run-2").unwrap());
    // another user's conversation is not found
    let error = start_run(
        &bed.factory,
        &StartRequest {
            user_id: "someone.else".to_string(),
            conversation_id: Some("conv-one".to_string()),
            ..request("hi")
        },
    )
    .unwrap_err();
    assert!(error.to_string().contains("no agent conversation"), "{error}");
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_node_that_lost_the_lease_mid_step_writes_nothing_more_and_the_new_holder_completes() {
    let bed = bed("lost");
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![
            tools(vec![tool(
                "x1",
                "test_read",
                json!({"key": "lost-read", "waitMs": 1200}),
            )]),
            fake::Reply::text("Done after the takeover."),
        ],
    );
    let started = start_run(&bed.factory, &request("Read slowly")).unwrap();
    let run_id = started.run_id.clone();
    wait_until("the call to run", || {
        call_statuses(&bed, &run_id) == [("test_read".to_string(), "AgtcRunning".to_string())]
    });
    // node B takes the lease while this node is inside the tool
    let mut row = run_row(&bed, &run_id);
    row.set("leaseOwner", Value::string("node-b"));
    row.set("leaseExpireDate", stamp(now_millis() + 60_000));
    row.update(&bed.facade).unwrap();
    let renewal = lease::renew(&bed.factory).unwrap();
    assert_eq!(renewal.lost, std::slice::from_ref(&run_id));
    let events_then = stored(&bed, &run_id).len();
    wait_until("the old step to stop", || !engine(&bed.factory).is_local(&run_id));
    assert_eq!(calls("lost-read").len(), 1, "the tool itself finished");
    // nothing more from this node: the call is not closed, no result, no event, the state is node B's
    assert_eq!(
        call_statuses(&bed, &run_id),
        [("test_read".to_string(), "AgtcRunning".to_string())]
    );
    let (history, _) = step::load_history(&bed.facade, &started.conversation_id).unwrap();
    assert!(history
        .iter()
        .all(|message| message.role != crate::provider::Role::Tool));
    assert_eq!(stored(&bed, &run_id).len(), events_then);
    let run = run_row(&bed, &run_id);
    assert_eq!(text_of(&run, "statusId").as_deref(), Some("AgrWorking"));
    assert_eq!(text_of(&run, "leaseOwner").as_deref(), Some("node-b"));
    assert_eq!(fake::requests(&bed.endpoint).len(), 1);

    // node B stops in turn; this node is the new holder, re-runs the read and completes
    let mut row = run_row(&bed, &run_id);
    row.set("leaseExpireDate", stamp(now_millis() - 1_000));
    row.update(&bed.facade).unwrap();
    assert_eq!(lease::sweep(&bed.factory).unwrap(), 1);
    assert_eq!(wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert_eq!(calls("lost-read").len(), 2);
    assert_eq!(
        call_statuses(&bed, &run_id),
        [("test_read".to_string(), "AgtcDone".to_string())]
    );
    let results = stored(&bed, &run_id)
        .iter()
        .filter(|event| event.event_type == "tool.result")
        .count();
    assert_eq!(results, 1, "only the new holder's result");
}

#[test]
fn a_lapsed_native_lease_cannot_write_or_renew_its_old_generation() {
    let bed = bed("lapsed");
    let _entered = bed.ctx.enter();
    let id = "lapsed-run";
    row(
        &bed.facade,
        RUN,
        &[("agentRunId", id), ("userId", USER), ("statusId", "AgrWorking")],
    );
    let node = engine(&bed.factory).node().to_string();
    let first = lease::claim_generation(&bed.facade, id, &node, 60000).unwrap().unwrap();
    engine(&bed.factory).claimed(id, first);
    let mut run = run_row(&bed, id);
    run.set("leaseExpireDate", stamp(1000));
    run.update(&bed.facade).unwrap();
    let old = Holder::at(&node, first);
    assert!(in_tx(&bed.facade, || held(&bed.facade, id, &old, Hold::Lease)).is_err_and(|err| is_lease_lost(&err)));
    let renewal = lease::renew(&bed.factory).unwrap();
    assert_eq!(renewal.renewed, 0);
    assert_eq!(renewal.lost, vec![id]);
    assert_eq!(
        lease::claim_generation(&bed.facade, id, &node, 60000).unwrap(),
        Some(first + 1)
    );
}

#[test]
fn a_stale_heartbeat_cannot_renew_a_new_claim_by_the_same_node() {
    let bed = bed("stale-heartbeat");
    let _entered = bed.ctx.enter();
    let id = "reclaimed-run";
    row(
        &bed.facade,
        RUN,
        &[("agentRunId", id), ("userId", USER), ("statusId", "AgrWorking")],
    );
    let node = engine(&bed.factory).node().to_string();
    let first = lease::claim_generation(&bed.facade, id, &node, 60_000)
        .unwrap()
        .unwrap();
    engine(&bed.factory).claimed(id, first);
    lease::release(&bed.facade, id, &node).unwrap();
    assert_eq!(
        lease::claim_generation(&bed.facade, id, &node, 60_000).unwrap(),
        Some(first + 1)
    );
    let renewal = lease::renew(&bed.factory).unwrap();
    assert_eq!(renewal.renewed, 0);
    assert_eq!(renewal.lost, vec![id]);
}

#[test]
fn a_write_needs_the_lease_and_a_lost_node_cannot_end_the_run() {
    let bed = bed("hold");
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        RUN,
        &[
            ("agentRunId", "run-hold"),
            ("userId", USER),
            ("statusId", "AgrWorking"),
            ("leaseOwner", "node-b"),
        ],
    );
    let node = engine(&bed.factory).node().to_string();
    let mut sink = EventSink::new(&bed.factory, &bed.facade, "run-hold", USER);
    let refused = transition(
        &bed.facade,
        &mut sink,
        "run-hold",
        RunState::Canceled,
        &Change::reason("canceled"),
    )
    .unwrap_err();
    assert!(is_lease_lost(&refused), "{refused}");
    sink.emit("error", json!({}));
    assert!(sink.flush().is_err_and(|error| is_lease_lost(&error)));
    assert_eq!(
        text_of(&run_row(&bed, "run-hold"), "statusId").as_deref(),
        Some("AgrWorking")
    );
    assert!(stored(&bed, "run-hold").is_empty());
    assert!(in_tx(&bed.facade, || held(
        &bed.facade,
        "run-hold",
        &Holder::node_only("node-b"),
        Hold::Lease
    ))
    .is_ok());
    assert!(in_tx(&bed.facade, || held(
        &bed.facade,
        "run-hold",
        &Holder::node_only(&node),
        Hold::LeaseOrNone
    ))
    .is_err());
}

/// HL-042: node A's renewal fails past the lease while its step is inside a tool, node B takes the run over and pauses
/// it, and the user's answer reaches A, which claims the run again. The old step's writes pass the owner check (A
/// owns the run again) but not the generation: only the new step's result is stored.
#[test]
fn a_step_of_an_older_holding_writes_nothing_once_the_run_is_claimed_again() {
    let bed = bed("generation");
    let _entered = bed.ctx.enter();
    let node = engine(&bed.factory).node().to_string();
    // a claim moves the generation on; a renewal keeps it
    row(
        &bed.facade,
        RUN,
        &[("agentRunId", "run-gen"), ("userId", USER), ("statusId", "AgrWorking")],
    );
    assert_eq!(
        lease::claim_generation(&bed.facade, "run-gen", "node-a", 60_000).unwrap(),
        Some(1)
    );
    assert_eq!(
        lease::claim_generation(&bed.facade, "run-gen", "node-a", 60_000).unwrap(),
        Some(1)
    );
    assert_eq!(
        lease::claim_generation(&bed.facade, "run-gen", "node-b", 60_000).unwrap(),
        None
    );
    lease::release(&bed.facade, "run-gen", "node-a").unwrap();
    assert_eq!(
        lease::claim_generation(&bed.facade, "run-gen", "node-b", 60_000).unwrap(),
        Some(2)
    );
    // a run bound to a durable job is never claimed by the legacy lease
    row(
        &bed.facade,
        RUN,
        &[
            ("agentRunId", "run-bound"),
            ("userId", USER),
            ("statusId", "AgrWorking"),
            ("durableJobRunId", "job-1"),
        ],
    );
    assert_eq!(
        lease::claim_generation(&bed.facade, "run-bound", "node-a", 60_000).unwrap(),
        None
    );

    fake::script(
        &bed.endpoint,
        vec![
            tools(vec![tool("g1", "test_read", json!({"key": "gen-read", "waitMs": 800}))]),
            fake::Reply::text("Done after the answer."),
        ],
    );
    let started = start_run(&bed.factory, &request("Read slowly")).unwrap();
    let run_id = started.run_id.clone();
    wait_until("the call to run", || {
        call_statuses(&bed, &run_id) == [("test_read".to_string(), "AgtcRunning".to_string())]
    });
    assert_eq!(int_of(&run_row(&bed, &run_id), "leaseGeneration"), Some(1));
    // A's renewal fails past the lease (no renew here); B takes the run over and pauses it for a question
    let mut lapsed = run_row(&bed, &run_id);
    lapsed.set("leaseExpireDate", stamp(now_millis() - 1_000));
    lapsed.update(&bed.facade).unwrap();
    assert_eq!(
        lease::claim_generation(&bed.facade, &run_id, "node-b", 60_000).unwrap(),
        Some(2)
    );
    row(
        &bed.facade,
        QUESTION,
        &[
            ("questionId", "q-gen"),
            ("agentRunId", &run_id),
            ("userId", USER),
            ("statusId", "AgqOpen"),
        ],
    );
    let mut paused = run_row(&bed, &run_id);
    paused.set("statusId", Value::string(RunState::InputRequired.status_id()));
    paused.set("pauseKindEnumId", Value::string(PauseKind::Question.enum_id()));
    paused.set("pauseRef", Value::string("q-gen"));
    paused.set("leaseOwner", Value::Null);
    paused.set("leaseExpireDate", Value::Null);
    paused.update(&bed.facade).unwrap();
    // the answer reaches A, which claims the run again while its old step is still inside the tool
    submit_input(&bed.factory, &run_id, USER, "message", "blue", None).unwrap();
    assert_eq!(int_of(&run_row(&bed, &run_id), "leaseGeneration"), Some(3));
    assert_eq!(
        text_of(&run_row(&bed, &run_id), "leaseOwner").as_deref(),
        Some(node.as_str())
    );

    assert_eq!(wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    wait_until("both reads to end", || calls("gen-read").len() == 2);
    let results = stored(&bed, &run_id)
        .iter()
        .filter(|event| event.event_type == "tool.result")
        .count();
    assert_eq!(results, 1, "only the new holding's result");
    let (history, _) = step::load_history(&bed.facade, &started.conversation_id).unwrap();
    assert_eq!(
        history
            .iter()
            .filter(|message| message.role == crate::provider::Role::Tool)
            .count(),
        1
    );
    assert_eq!(
        call_statuses(&bed, &run_id),
        [("test_read".to_string(), "AgtcDone".to_string())]
    );
    // a write of the first holding is refused by its generation, whoever owns the run now
    let stale = in_tx(&bed.facade, || {
        held(&bed.facade, &run_id, &Holder::at(&node, 1), Hold::LeaseOrNone)
    })
    .unwrap_err();
    assert!(is_lease_lost(&stale), "{stale}");
    assert!(in_tx(&bed.facade, || held(
        &bed.facade,
        &run_id,
        &Holder::at(&node, 3),
        Hold::LeaseOrNone
    ))
    .is_ok());
}

#[test]
fn an_agent_serves_only_the_surfaces_it_names_and_run_as_is_for_internal_callers() {
    let bed = bed("surfaces");
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        "moqui.security.UserAccount",
        &[("userId", "job.runner"), ("username", "job.runner")],
    );
    row(
        &bed.facade,
        "moqui.agent.AgentDefinition",
        &[("agentId", "plain"), ("featureId", "assist")],
    );
    row(
        &bed.facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "jobber"),
            ("featureId", "assist"),
            ("surfaces", "job"),
            ("runAsUserId", "job.runner"),
        ],
    );
    let plain = AgentDef::load(&bed.facade, "plain").unwrap().unwrap();
    assert!(plain.serves(Surface::Drawer) && plain.serves(Surface::Tui));
    assert!(!plain.serves(Surface::Job) && !plain.serves(Surface::Chat) && !plain.serves(Surface::Mcp));
    let refused = start_run(
        &bed.factory,
        &StartRequest {
            agent_id: "plain".to_string(),
            surface: Surface::Job,
            ..request("hi")
        },
    )
    .unwrap_err();
    assert!(
        refused.to_string().contains("does not serve the job surface"),
        "{refused}"
    );
    for (flag, expected) in [(false, None), (true, Some("job.runner"))] {
        let started = start_run(
            &bed.factory,
            &StartRequest {
                agent_id: "jobber".to_string(),
                surface: Surface::Job,
                run_as_agent_user: flag,
                ..request("nightly")
            },
        )
        .unwrap();
        assert_eq!(
            text_of(&run_row(&bed, &started.run_id), "runAsUserId").as_deref(),
            expected
        );
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap();
    }
}

#[test]
fn a_parallel_batch_keeps_to_the_tool_call_cap() {
    let bed = bed("batchcap");
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![tools(vec![
            tool("q1", "test_read", json!({"key": "cap-a"})),
            tool("q2", "test_read", json!({"key": "cap-b"})),
            tool("q3", "test_read", json!({"key": "cap-c"})),
        ])],
    );
    let started = start_run(
        &bed.factory,
        &StartRequest {
            limits: RunLimits {
                max_tool_calls: Some(2),
                ..RunLimits::default()
            },
            ..request("Read three")
        },
    )
    .unwrap();
    // the cap is reached: the interactive run asks to go on
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::InputRequired
    );
    assert_eq!(
        (calls("cap-a").len(), calls("cap-b").len(), calls("cap-c").len()),
        (1, 1, 0)
    );
    assert_eq!(int_of(&run_row(&bed, &started.run_id), "toolCallCount"), Some(2));
    let statuses: Vec<String> = call_statuses(&bed, &started.run_id)
        .into_iter()
        .map(|(_, status)| status)
        .collect();
    assert_eq!(statuses, ["AgtcDone", "AgtcDone", "AgtcFailed"]);
}

#[test]
fn a_pause_past_its_expiry_fails_the_run_at_the_sweep() {
    let bed = bed("expiry");
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        QUESTION,
        &[
            ("questionId", "q-old"),
            ("agentRunId", "run-paused"),
            ("statusId", "AgqOpen"),
        ],
    );
    row(
        &bed.facade,
        RUN,
        &[
            ("agentRunId", "run-paused"),
            ("userId", USER),
            ("statusId", "AgrInputRequired"),
            ("pauseKindEnumId", "AgpsQuestion"),
            ("pauseRef", "q-old"),
        ],
    );
    row(
        &bed.facade,
        RUN,
        &[
            ("agentRunId", "run-waiting"),
            ("userId", USER),
            ("statusId", "AgrInputRequired"),
        ],
    );
    let mut paused = run_row(&bed, "run-paused");
    paused.set("pauseExpireDate", stamp(now_millis() - 1_000));
    paused.update(&bed.facade).unwrap();
    let mut waiting = run_row(&bed, "run-waiting");
    waiting.set("pauseExpireDate", stamp(now_millis() + 60_000));
    waiting.update(&bed.facade).unwrap();
    assert_eq!(lease::expire_pauses(&bed.factory).unwrap(), 1);
    let ended = run_row(&bed, "run-paused");
    assert_eq!(text_of(&ended, "statusId").as_deref(), Some("AgrFailed"));
    assert_eq!(text_of(&ended, "errorCode").as_deref(), Some("pause_expired"));
    let question = bed
        .facade
        .find(QUESTION)
        .unwrap()
        .eq("questionId", Value::string("q-old"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&question, "statusId").as_deref(), Some("AgqExpired"));
    assert_eq!(
        text_of(&run_row(&bed, "run-waiting"), "statusId").as_deref(),
        Some("AgrInputRequired")
    );
}

#[test]
fn a_watch_hides_nothing_from_another_stream_and_a_follower_fills_a_gap_from_the_database() {
    let bed = bed("hub");
    let _entered = bed.ctx.enter();
    let hub = engine(&bed.factory).hub();
    // one client replayed through 100; another starts at 0 and still gets everything
    let _high = hub.watch(&bed.factory, "run-hub", 100);
    let mut low = hub::Follower::new(&hub, "run-hub", 0);
    hub.push_stored(
        "run-hub",
        (1..=3)
            .map(|seq| (seq, "status".to_string(), json!({"n": seq})))
            .collect(),
    );
    let got: Vec<i64> = low
        .next(&hub, &bed.facade, Duration::ZERO)
        .unwrap()
        .iter()
        .filter_map(|event| event.seq)
        .collect();
    assert_eq!(got, [1, 2, 3]);

    // a run that moved from a remote node to this one: the tail had 1 and 2, this node writes 5 and 6
    row(
        &bed.facade,
        RUN,
        &[
            ("agentRunId", "run-moved"),
            ("userId", USER),
            ("statusId", "AgrWorking"),
        ],
    );
    for seq in 1..=6 {
        let mut event = bed.facade.make_value(events::RUN_EVENT).unwrap();
        event.set("agentRunId", Value::string("run-moved"));
        event.set("eventSeq", Value::I64(seq));
        event.set("eventType", Value::string("status"));
        event.set("payloadJson", Value::string(json!({"n": seq}).to_string()));
        event.create(&bed.facade).unwrap();
    }
    let mut follower = hub::Follower::new(&hub, "run-moved", 0);
    let stored_event = |seq: i64| (seq, "status".to_string(), json!({"n": seq}));
    hub.push_stored("run-moved", vec![stored_event(1), stored_event(2)]);
    hub.push_stored("run-moved", vec![stored_event(5), stored_event(6)]);
    let mut seqs: Vec<i64> = follower
        .next(&hub, &bed.facade, Duration::ZERO)
        .unwrap()
        .iter()
        .filter_map(|event| event.seq)
        .collect();
    // the late ones go in the ring too, and the follower that sent them leaves them out
    hub.push_stored("run-moved", vec![stored_event(3), stored_event(4)]);
    seqs.extend(
        follower
            .next(&hub, &bed.facade, Duration::ZERO)
            .unwrap()
            .iter()
            .filter_map(|event| event.seq),
    );
    assert_eq!(seqs, [1, 2, 3, 4, 5, 6]);
    let ring: Vec<i64> = hub
        .wait("run-moved", None, Duration::ZERO)
        .iter()
        .filter_map(|event| event.seq)
        .collect();
    assert_eq!(ring, [1, 2, 5, 6, 3, 4]);
}

/// HL-021: one active run among many watched unrelated runs wakes only its own follower, and that follower looks at
/// only the events it has not read, not the run's whole ring.
#[test]
fn an_event_wakes_only_its_own_runs_followers_and_they_read_only_what_is_new() {
    let hub = Arc::new(RunHub::new());
    for n in 0..2000 {
        hub.push_live("run-busy", "text.delta", json!({"n": n}));
    }
    let quiet: Vec<String> = (0..40).map(|n| format!("run-quiet-{n}")).collect();
    for run_id in &quiet {
        for n in 0..50 {
            hub.push_live(run_id, "status", json!({"n": n}));
        }
    }
    let end_of = |run_id: &str| hub.wait(run_id, None, Duration::ZERO).last().map(|event| event.index);
    let before = hub.stats();
    // each read of a ring, and each wait as it begins, takes the hub's lock once
    let taken = |times: u64| {
        let deadline = Instant::now() + WAIT;
        while hub.stats().locks - before.locks < times {
            assert!(Instant::now() < deadline, "the waiters do not come");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let waiters: Vec<_> = quiet
        .iter()
        .map(|run_id| {
            let (hub, run_id, cursor) = (Arc::clone(&hub), run_id.clone(), end_of(run_id));
            std::thread::spawn(move || hub.wait(&run_id, cursor, Duration::from_millis(600)).len())
        })
        .collect();
    taken(2 * 40);
    let follower = {
        let (hub, cursor) = (Arc::clone(&hub), end_of("run-busy"));
        std::thread::spawn(move || {
            let mut cursor = cursor;
            let mut got = 0;
            let deadline = Instant::now() + WAIT;
            while got < 100 && Instant::now() < deadline {
                let events = hub.wait("run-busy", cursor, Duration::from_millis(200));
                cursor = events.last().map(|event| event.index).or(cursor);
                got += events.len();
            }
            got
        })
    };
    taken(2 * 40 + 2);
    let after_reads = hub.stats();
    for n in 0..100 {
        hub.push_live("run-busy", "text.delta", json!({"n": n}));
        if n % 10 == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    assert_eq!(follower.join().unwrap(), 100);
    for waiter in waiters {
        assert_eq!(
            waiter.join().unwrap(),
            0,
            "a quiet run's waiter got nothing and only timed out"
        );
    }
    let after = hub.stats();
    // the end_of reads above looked at each ring once; after them only the 100 new events were looked at
    assert_eq!(after.inspected - after_reads.inspected, 100);
    assert_eq!(after_reads.inspected - before.inspected, 2000 + 40 * 50);
    let woken = after.wakeups - before.wakeups;
    assert!(
        (1..=100).contains(&woken),
        "only the busy run's follower wakes: {woken}"
    );
}

/// HL-021 measurement, opt-in: one active run among quiet watchers, each quiet one following a run of its own with a
/// filled ring and waking at the stream's keep-alive poll. The active run gets a text delta every millisecond, read by
/// one follower; per event it prints the waiters woken, the ring events looked at, the hub lock's takings and hold
/// time, the share of the wall time the lock was held, and the delivery latency from push to the follower's read.
/// Run it with `cargo test -p moqui-llm --lib hub_work_per_event_by_watchers -- --ignored --nocapture`.
#[test]
#[ignore = "measurement: prints run hub work per event as quiet watchers grow"]
fn hub_work_per_event_by_watchers() {
    use std::sync::atomic::{AtomicBool, Ordering};
    const EVENTS: usize = 2000;
    for watchers in [0usize, 64, 256, 512] {
        let hub = Arc::new(RunHub::new());
        let stop = Arc::new(AtomicBool::new(false));
        let quiet: Vec<_> = (0..watchers)
            .map(|n| {
                let run_id = format!("run-quiet-{n}");
                for i in 0..64 {
                    hub.push_live(&run_id, "status", json!({"n": i}));
                }
                let (hub, stop) = (Arc::clone(&hub), Arc::clone(&stop));
                std::thread::spawn(move || {
                    let mut cursor = hub.wait(&run_id, None, Duration::ZERO).last().map(|event| event.index);
                    while !stop.load(Ordering::Relaxed) {
                        let events = hub.wait(&run_id, cursor, stream::POLL);
                        cursor = events.last().map(|event| event.index).or(cursor);
                    }
                })
            })
            .collect();
        let start = Instant::now();
        let follower = {
            let hub = Arc::clone(&hub);
            std::thread::spawn(move || {
                let mut cursor = None;
                let mut latencies = Vec::with_capacity(EVENTS);
                while latencies.len() < EVENTS {
                    for event in hub.wait("run-busy", cursor, stream::POLL) {
                        cursor = Some(event.index);
                        let at = event.payload["at"].as_u64().unwrap();
                        let now = u64::try_from(start.elapsed().as_nanos()).unwrap();
                        latencies.push(now.saturating_sub(at));
                    }
                }
                latencies
            })
        };
        std::thread::sleep(Duration::from_millis(100));
        let before = hub.stats();
        let began = Instant::now();
        for n in 0..EVENTS {
            let at = u64::try_from(start.elapsed().as_nanos()).unwrap();
            hub.push_live("run-busy", "text.delta", json!({"n": n, "at": at, "text": "a token "}));
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut latencies = follower.join().unwrap();
        let wall = began.elapsed();
        let after = hub.stats();
        stop.store(true, Ordering::Relaxed);
        for watcher in quiet {
            watcher.join().unwrap();
        }
        latencies.sort_unstable();
        let micros = |q: f64| latencies[((latencies.len() - 1) as f64 * q) as usize] as f64 / 1e3;
        let per = |count: u64| count as f64 / EVENTS as f64;
        let held = after.lock_held - before.lock_held;
        println!(
            "{watchers:>4} quiet watchers: per event {:.2} wakeups, {:.2} events inspected, {:.2} lock takings, \
             {:.2} us lock held; lock held {:.3}% of {:.2} s; delivery p50 {:.0} us, p99 {:.0} us, max {:.0} us",
            per(after.wakeups - before.wakeups),
            per(after.inspected - before.inspected),
            per(after.locks - before.locks),
            held.as_secs_f64() * 1e6 / EVENTS as f64,
            held.as_secs_f64() * 100.0 / wall.as_secs_f64(),
            wall.as_secs_f64(),
            micros(0.5),
            micros(0.99),
            micros(1.0),
        );
    }
}

/// HL-021: a follower behind a ring that wrapped gets the stored events the ring dropped from the database, then the
/// ring's, each once and in order, and the live events after them.
#[test]
fn a_follower_behind_a_wrapped_ring_fills_the_gap_from_the_database() {
    let bed = bed("hub-wrap");
    let _entered = bed.ctx.enter();
    let hub = engine(&bed.factory).hub();
    row(
        &bed.facade,
        RUN,
        &[("agentRunId", "run-wrap"), ("userId", USER), ("statusId", "AgrWorking")],
    );
    let total = i64::try_from(hub::RING).unwrap() + 10;
    for seq in 1..=10 {
        let mut event = bed.facade.make_value(events::RUN_EVENT).unwrap();
        event.set("agentRunId", Value::string("run-wrap"));
        event.set("eventSeq", Value::I64(seq));
        event.set("eventType", Value::string("status"));
        event.set("payloadJson", Value::string(json!({"n": seq}).to_string()));
        event.create(&bed.facade).unwrap();
    }
    hub.push_stored(
        "run-wrap",
        (1..=total)
            .map(|seq| (seq, "status".to_string(), json!({"n": seq})))
            .collect(),
    );
    let ring = hub.wait("run-wrap", None, Duration::ZERO);
    assert_eq!(ring.len(), hub::RING, "the ring wrapped");
    assert_eq!(ring.first().and_then(|event| event.seq), Some(11));
    // a cursor before the ring's start reads the whole ring, not past its end
    assert_eq!(hub.wait("run-wrap", Some(3), Duration::ZERO).len(), hub::RING);
    let mut follower = hub::Follower::new(&hub, "run-wrap", 0);
    let seqs: Vec<i64> = follower
        .next(&hub, &bed.facade, Duration::ZERO)
        .unwrap()
        .iter()
        .filter_map(|event| event.seq)
        .collect();
    assert_eq!(seqs, (1..=total).collect::<Vec<_>>());
    hub.push_live("run-wrap", "text.delta", json!({"delta": "x"}));
    let live = follower.next(&hub, &bed.facade, Duration::ZERO).unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!((live[0].seq, live[0].event_type.as_str()), (None, "text.delta"));
    assert_eq!(follower.last(), total);
}

/// The steps of a run in order: input and cached tokens, and whether a compaction came before the step's call.
fn step_usage(bed: &Bed, run_id: &str) -> Vec<(u64, u64, bool)> {
    let compacted: Vec<i64> = stored(bed, run_id)
        .iter()
        .filter(|event| event.event_type == "compaction")
        .filter_map(|event| event.payload["stepSeq"].as_i64())
        .collect();
    bed.facade
        .find("moqui.agent.AgentRunStep")
        .unwrap()
        .eq("agentRunId", Value::string(run_id))
        .order_by("stepSeq", false)
        .list()
        .unwrap()
        .values()
        .iter()
        .map(|row| {
            let count = |field: &str| u64::try_from(int_of(row, field).unwrap_or(0)).unwrap_or(0);
            let seq = int_of(row, "stepSeq").unwrap_or(0);
            (
                count("inputTokens"),
                count("cachedInputTokens"),
                compacted.contains(&seq),
            )
        })
        .collect()
}

/// The drawer's Summarize earlier messages (plans/archive/LLM-A2A-Assist2.md AS10): the conversation's request is taken by its
/// next run, which summarizes the earlier turns on the agent's model before its first call though the window is far
/// from its watermark, and clears it, so one request is one summary.
#[test]
fn a_summary_the_user_asked_for_is_the_next_runs_first_call_and_is_taken_once() {
    let bed = bed("asked");
    let _entered = bed.ctx.enter();
    let mut conversation: Option<String> = None;
    let turn = |text: &str, replies: Vec<fake::Reply>, conversation: &mut Option<String>| {
        fake::script(&bed.endpoint, replies);
        let started = start_run(
            &bed.factory,
            &StartRequest {
                conversation_id: conversation.clone(),
                ..request(text)
            },
        )
        .unwrap();
        assert_eq!(
            wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
            RunState::Completed,
            "{text}"
        );
        *conversation = Some(started.conversation_id.clone());
        started.run_id
    };
    for n in 0..4 {
        turn(
            &format!("Question {n}"),
            vec![fake::Reply::text(&format!("Answer {n}"))],
            &mut conversation,
        );
    }
    let conversation_id = conversation.clone().unwrap();
    let flag = |bed: &Bed| {
        let row = bed
            .facade
            .find(super::CONVERSATION)
            .unwrap()
            .eq("conversationId", Value::string(&conversation_id))
            .disable_authz()
            .one()
            .unwrap()
            .unwrap();
        (text_of(&row, "summarizeNext"), int_of(&row, "compactedThroughSeq"))
    };
    let set = |bed: &Bed| {
        let mut row = bed
            .facade
            .find(super::CONVERSATION)
            .unwrap()
            .eq("conversationId", Value::string(&conversation_id))
            .disable_authz()
            .one()
            .unwrap()
            .unwrap();
        row.set("summarizeNext", Value::string("Y"));
        row.update(&bed.facade).unwrap();
    };
    assert_eq!(flag(&bed), (None, None), "nothing was compacted under the watermark");
    set(&bed);
    // the summary call first, on the agent's model, then the turn's own
    let asked = turn(
        "Question 4",
        vec![
            fake::Reply::text("Earlier: four questions, each answered."),
            fake::Reply::text("Answer 4"),
        ],
        &mut conversation,
    );
    let (taken, through) = flag(&bed);
    assert_eq!(taken, None, "the request is taken by the run");
    assert!(through.is_some(), "the earlier turns are compacted");
    let compactions = stored(&bed, &asked)
        .iter()
        .filter(|event| event.event_type == "compaction")
        .count();
    assert_eq!(compactions, 1);
    // the next run does not summarize again
    let after = turn("Question 5", vec![fake::Reply::text("Answer 5")], &mut conversation);
    assert_eq!(
        stored(&bed, &after)
            .iter()
            .filter(|event| event.event_type == "compaction")
            .count(),
        0
    );
}

/// The check of phase 13.7: a scripted 40-turn conversation on a 32k model, each turn a screen-sized page read and an
/// answer, stays within its budget with at most 3 compactions, and between compactions the provider (the fake reports
/// as cached the longest common prefix with the request before, as a prefix-caching server does) reads at least 90% of
/// each prompt from its cache.
#[test]
fn a_forty_turn_conversation_at_32k_stays_within_budget_with_few_compactions_and_a_warm_cache() {
    let bed = bed("window");
    let _entered = bed.ctx.enter();
    let mut conversation: Option<String> = None;
    let mut steps = Vec::new();
    let mut compactions = 0;
    let start = jiff::civil::date(2026, 10, 21)
        .at(9, 0, 0, 0)
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .unwrap();
    for turn in 0..40 {
        let page = format!("Page{turn:02}");
        fake::script(
            &bed.endpoint,
            vec![
                tools(vec![tool(
                    &format!("p{turn}"),
                    "test_page",
                    json!({"page": page, "size": 4000}),
                )]),
                fake::Reply::text(&format!("{page} has its rows open; the first is {page}-001.")),
            ],
        );
        let tail = crate::prompt::build_tail(&crate::prompt::TailSpec {
            now: Some(start.saturating_add(jiff::SignedDuration::from_mins(turn * 3))),
            page: Some((format!("/apps/test/{page}"), page.clone())),
            ..crate::prompt::TailSpec::default()
        });
        let started = start_run(
            &bed.factory,
            &StartRequest {
                conversation_id: conversation.clone(),
                tail: Some(tail),
                ..request(&format!("Open {page} and tell me its first row."))
            },
        )
        .unwrap();
        assert_eq!(
            wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
            RunState::Completed,
            "turn {turn}"
        );
        let result = text_of(&run_row(&bed, &started.run_id), "resultJson").unwrap();
        assert!(result.contains(&format!("{page}-001")), "turn {turn}: {result}");
        compactions += stored(&bed, &started.run_id)
            .iter()
            .filter(|event| event.event_type == "compaction")
            .count();
        steps.extend(step_usage(&bed, &started.run_id));
        conversation = Some(started.conversation_id);
    }
    assert_eq!(steps.len(), 80);
    let model = crate::conf::ModelConf {
        context_window: Some(32_768),
        ..crate::conf::ModelConf::new("window", "e", "m")
    };
    let window = crate::tokens::Window::for_model(&model, None, false);
    let largest = steps.iter().map(|(input, _, _)| *input).max().unwrap();
    assert!(
        largest <= window.budget,
        "a prompt of {largest} tokens is over the budget of {}",
        window.budget
    );
    assert!((1..=3).contains(&compactions), "{compactions} compactions");
    // the prefix keeps room to grow (AS32): the first prompt, the prefix and one short message, is at most a fifth of
    // the window's budget, with the compact Constitution a 32k model gets
    let first = steps[0].0;
    let prefix = fake::requests(&bed.endpoint)[0].to_string();
    assert!(
        prefix.contains("run_tool rule"),
        "a 32k model gets the compact Constitution"
    );
    assert!(
        first * 5 <= window.budget,
        "the first prompt is {first} tokens, over a fifth of the budget of {}",
        window.budget
    );
    // the cache-hit ratio of each stretch between compactions, the first call of a stretch (a cold cache) left out
    let mut segments: Vec<(u64, u64)> = vec![(0, 0)];
    for (index, (input, cached, compacted)) in steps.iter().enumerate() {
        if *compacted {
            segments.push((0, 0));
            continue;
        }
        if index == 0 {
            continue;
        }
        let segment = segments.last_mut().unwrap();
        segment.0 += cached;
        segment.1 += input;
    }
    assert_eq!(segments.len(), compactions + 1);
    for (at, (cached, input)) in segments.iter().enumerate() {
        // a compaction on the conversation's last call leaves a stretch with no call after it, and no ratio
        if *input == 0 {
            continue;
        }
        let ratio = *cached as f64 / *input as f64;
        assert!(
            ratio >= 0.9,
            "stretch {at}: {cached} of {input} prompt tokens cached ({ratio:.3})"
        );
    }
    // the history the model reads now: older results are digests, the last turns whole, the newest message untouched
    let (history, tail) = step::load_history(&bed.facade, conversation.as_deref().unwrap()).unwrap();
    let digests = history
        .iter()
        .filter(|message| message.text.starts_with("[digest] test_page"))
        .count();
    assert!(digests >= 20, "{digests} digests");
    assert!(history
        .iter()
        .rev()
        .filter(|message| message.role == crate::provider::Role::Tool)
        .take(2)
        .all(|message| message.text.ends_with("--- ok")));
    assert!(tail.is_some_and(|tail| tail.contains("page /apps/test/Page39")));
}

#[test]
fn a_json_mode_model_gets_signatures_and_protocol_text_and_an_invalid_reply_is_asked_once_more() {
    let bed = bed_model("json", "", "", r#"tool-mode="json""#);
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![
            fake::Reply::text(r#"{"tool": "test_read", "args": {"key": "json-mode"}}"#),
            fake::Reply::text(r#"{"tool": "test_read", "args": {"key": "#),
            fake::Reply::text(r#"{"reply": "It read json-mode once."}"#),
        ],
    );
    let started = start_run(&bed.factory, &request("Read json-mode")).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    assert_eq!(calls("json-mode").len(), 1);
    let sent = fake::requests(&bed.endpoint);
    assert_eq!(sent.len(), 3);
    assert!(sent.iter().all(|body| body["tools"] == json!([])), "no native tools");
    let system = sent[0]["system"].as_str().unwrap();
    assert!(
        system.contains("Each reply is exactly one JSON object")
            && system.contains("- test_read(key: string, waitMs?: integer): Reads a test value.")
    );
    assert!(
        system.ends_with("their profile language is English."),
        "the language line is last"
    );
    // the call goes back as the text the model wrote, its result as a user message
    assert_eq!(roles(&sent[1]), ["user", "assistant", "user"]);
    assert_eq!(
        sent[1]["messages"][1]["text"],
        json!(r#"{"tool": "test_read", "args": {"key": "json-mode"}}"#)
    );
    assert_eq!(
        sent[1]["messages"][2]["text"],
        json!("<result tool=\"test_read\">\nread json-mode #1\n</result>")
    );
    assert!(sent[1]["messages"][1].get("tool_calls").is_none());
    // the invalid reply was asked once more with the protocol's reminder
    assert_eq!(roles(&sent[2]), ["user", "assistant", "user", "assistant", "user"]);
    assert_eq!(sent[2]["messages"][4]["text"], json!(crate::json_mode::RETRY_NOTE));
    let result = text_of(&run_row(&bed, &started.run_id), "resultJson").unwrap();
    assert!(result.contains("It read json-mode once."), "{result}");
    // the history keeps what the model wrote, and the next turn sends it again
    let (history, _) = step::load_history(&bed.facade, &started.conversation_id).unwrap();
    assert_eq!(
        history[1].raw.as_deref(),
        Some(r#"{"tool": "test_read", "args": {"key": "json-mode"}}"#)
    );
    // the call's id is the run's own, so another run's first call is not taken for it
    assert_eq!(history[1].tool_calls[0].id, format!("json_{}_1_0", started.run_id));
    assert_eq!(history.last().unwrap().text, "It read json-mode once.");
    assert_eq!(
        history.last().unwrap().raw.as_deref(),
        Some(r#"{"reply": "It read json-mode once."}"#)
    );
}

#[test]
fn a_native_model_that_writes_a_call_as_text_gets_it_run() {
    let bed = bed("leaked");
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![
            fake::Reply::text(
                "<tool_call>\n{\"name\": \"test_read\", \"arguments\": {\"key\": \"leaked\"}}\n</tool_call>",
            ),
            fake::Reply::text("Read it."),
        ],
    );
    let started = start_run(&bed.factory, &request("Read leaked")).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    assert_eq!(calls("leaked").len(), 1);
    assert_eq!(
        call_statuses(&bed, &started.run_id),
        [("test_read".to_string(), "AgtcDone".to_string())]
    );
    let events = stored(&bed, &started.run_id);
    assert!(events
        .iter()
        .any(|event| event.event_type == "step.restart"
            && event.payload["reason"] == json!("tool calls written as text")));
}

#[test]
fn arguments_the_deterministic_repair_cannot_fit_get_one_schema_constrained_call() {
    let bed = bed("schema-repair");
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        "moqui.llm.LlmModelCapability",
        &[
            ("modelId", &bed.endpoint),
            ("capability", "json-schema"),
            ("verdict", "yes"),
            ("source", "admin"),
        ],
    );
    fake::script(
        &bed.endpoint,
        vec![
            tools(vec![tool("r1", "test_read", json!({"theKey": "repaired"}))]),
            fake::Reply::text(r#"{"key": "repaired"}"#),
            fake::Reply::text("Read it."),
        ],
    );
    let started = start_run(&bed.factory, &request("Read repaired")).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    assert_eq!(calls("repaired").len(), 1, "the repaired call ran");
    let sent = fake::requests(&bed.endpoint);
    let repair = &sent[1];
    assert!(repair["system"]
        .as_str()
        .unwrap()
        .starts_with("You fix the arguments of a tool call"));
    assert_eq!(repair["schema"]["required"], json!(["key"]));
    assert_run_counts_every_call(&bed, &started.run_id, 3);
    // prose where the arguments were asked for is refused: the call fails with what was wrong
    fake::script(
        &bed.endpoint,
        vec![
            tools(vec![tool("r2", "test_read", json!({"theKey": "prose"}))]),
            fake::Reply::text("The key should be prose, I think."),
            fake::Reply::text("It did not fit."),
        ],
    );
    let again = start_run(&bed.factory, &request("Read prose")).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &again.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    assert!(calls("prose").is_empty());
    let (history, _) = step::load_history(&bed.facade, &again.conversation_id).unwrap();
    assert!(history
        .iter()
        .any(|message| message.text.contains("\"error\":\"arguments\"")));
}

#[test]
fn the_same_call_failing_the_same_way_twice_is_answered_repeated_and_a_model_caps_its_tool_calls() {
    let bed = bed_model("repeated", "", "", r#"max-tool-calls="3""#);
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![
            tools(vec![tool("a1", "test_read", json!({}))]),
            tools(vec![tool("a2", "test_read", json!({}))]),
            fake::Reply::text("It keeps failing."),
        ],
    );
    let started = start_run(&bed.factory, &request("Read nothing")).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    let (history, _) = step::load_history(&bed.facade, &started.conversation_id).unwrap();
    let results: Vec<&str> = history
        .iter()
        .filter(|message| message.role == crate::provider::Role::Tool)
        .map(|message| message.text.as_str())
        .collect();
    assert!(results[0].contains("\"error\":\"arguments\""), "{}", results[0]);
    assert!(results[1].contains("\"error\":\"repeated\""), "{}", results[1]);
    // the model's max-tool-calls: the fourth call of a run is refused with the budget error
    fake::script(
        &bed.endpoint,
        vec![
            tools(
                (1..=4)
                    .map(|n| tool(&format!("b{n}"), "test_read", json!({"key": format!("cap{n}")})))
                    .collect(),
            ),
            fake::Reply::text("Three were read."),
        ],
    );
    let capped = start_run(&bed.factory, &request("Read four")).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &capped.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    let statuses: Vec<String> = call_statuses(&bed, &capped.run_id)
        .into_iter()
        .map(|(_, status)| status)
        .collect();
    assert_eq!(
        statuses.iter().filter(|status| *status == "AgtcDone").count(),
        3,
        "{statuses:?}"
    );
    let (history, _) = step::load_history(&bed.facade, &capped.conversation_id).unwrap();
    assert!(history
        .iter()
        .any(|message| message.text.contains("\"error\":\"budget\"")));
}

#[test]
fn the_intent_hint_goes_into_the_stored_tail_once() {
    let bed = bed_model("intent", "", "", r#"intent-prefilter="hint""#);
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![
            fake::Reply::text("\"data\""),
            tools(vec![tool("i1", "test_read", json!({"key": "intent"}))]),
            fake::Reply::text("Counted."),
        ],
    );
    let tail = crate::prompt::build_tail(&crate::prompt::TailSpec {
        page: Some(("/apps/system/Visit/VisitList".to_string(), "Visits".to_string())),
        ..crate::prompt::TailSpec::default()
    });
    let started = start_run(
        &bed.factory,
        &StartRequest {
            tail: Some(tail),
            ..request("How many visits came today?")
        },
    )
    .unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    let sent = fake::requests(&bed.endpoint);
    assert_eq!(sent.len(), 3, "the pre-call, then the turn's two calls");
    assert!(sent[0]["system"]
        .as_str()
        .unwrap()
        .starts_with("declare function route(message: string)"));
    assert_eq!(
        sent[0]["messages"][0]["text"],
        json!("route(\"How many visits came today?\")")
    );
    for body in &sent[1..] {
        let text = body["messages"][0]["text"].as_str().unwrap();
        assert!(text.contains("likely: data\n</context>"), "{text}");
    }
    assert_eq!(
        sent[1]["messages"][0]["text"], sent[2]["messages"][0]["text"],
        "the tail is the same bytes"
    );
    assert_run_counts_every_call(&bed, &started.run_id, 3);
}

/// The run's token totals are its calls' in the call log, its side calls among them.
fn assert_run_counts_every_call(bed: &Bed, run_id: &str, calls: usize) {
    let rows = bed
        .facade
        .find("moqui.llm.LlmCall")
        .unwrap()
        .eq("agentRunId", Value::string(run_id))
        .list()
        .unwrap();
    assert_eq!(rows.values().len(), calls);
    let sum = |field: &str| {
        rows.values()
            .iter()
            .map(|row| int_of(row, field).unwrap_or(0))
            .sum::<i64>()
    };
    let run = run_row(bed, run_id);
    assert_eq!(int_of(&run, "inputTokens"), Some(sum("inputTokens")), "input tokens");
    assert_eq!(int_of(&run, "outputTokens"), Some(sum("outputTokens")), "output tokens");
    assert!(int_of(&run, "inputTokens").unwrap() > 0);
}

/// On a one-slot local server (the fake's `single_slot`), the intent hint's pre-call evicts the conversation's prompt,
/// so the turn's call reads almost nothing from the cache; with a cache per conversation it costs nothing (plan 7.9).
#[test]
fn on_a_single_slot_server_the_intent_hint_costs_the_prefix_cache() {
    let ratio = |name: &str, model: &str, hint: bool, slot: bool| -> f64 {
        let bed = bed_model(name, "", "", model);
        let _entered = bed.ctx.enter();
        fake::single_slot(&bed.endpoint, slot);
        let mut conversation: Option<String> = None;
        let (mut cached, mut input) = (0u64, 0u64);
        for turn in 0..6 {
            let mut replies = Vec::new();
            if hint {
                replies.push(fake::Reply::text("answer"));
            }
            replies.push(fake::Reply::text(&format!(
                "Answer {turn}: {}",
                "words of the answer ".repeat(20)
            )));
            fake::script(&bed.endpoint, replies);
            let tail = crate::prompt::build_tail(&crate::prompt::TailSpec {
                page: Some((format!("/apps/test/Page{turn}"), String::new())),
                ..crate::prompt::TailSpec::default()
            });
            let started = start_run(
                &bed.factory,
                &StartRequest {
                    conversation_id: conversation.clone(),
                    tail: Some(tail),
                    ..request(&format!("Question {turn}"))
                },
            )
            .unwrap();
            assert_eq!(
                wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
                RunState::Completed
            );
            if turn > 0 {
                for (step_input, step_cached, _) in step_usage(&bed, &started.run_id) {
                    cached += step_cached;
                    input += step_input;
                }
            }
            conversation = Some(started.conversation_id);
        }
        fake::single_slot(&bed.endpoint, false);
        cached as f64 / input.max(1) as f64
    };
    let plain = ratio("slot-plain", "", false, true);
    let hinted = ratio("slot-hint", r#"intent-prefilter="hint""#, true, true);
    let keyed = ratio("slot-keyed", r#"intent-prefilter="hint""#, true, false);
    eprintln!(
        "cache ratio on one slot: {plain:.3} with no hint, {hinted:.3} with the hint; {keyed:.3} with a cache per key"
    );
    assert!(plain >= 0.85, "{plain}");
    assert!(hinted <= 0.2, "{hinted}");
    assert!(keyed >= 0.85, "{keyed}");
}

#[test]
fn external_harness_runs_are_never_claimed_or_recovered_by_the_native_engine() {
    let bed = bed("external-harness");
    row(
        &bed.facade,
        RUN,
        &[
            ("agentRunId", "external-run"),
            ("userId", USER),
            ("statusId", "AgrWorking"),
            ("externalHarnessId", "steward-t3"),
        ],
    );
    let mut run = bed
        .facade
        .find(RUN)
        .unwrap()
        .eq("agentRunId", Value::string("external-run"))
        .one()
        .unwrap()
        .unwrap();
    run.set("submittedDate", stamp(now_millis() - 600_000));
    run.set("leaseExpireDate", stamp(now_millis() - 600_000));
    run.update(&bed.facade).unwrap();
    assert!(!lease::claim(&bed.facade, "external-run", "native-node", 60_000).unwrap());
    assert_eq!(lease::sweep(&bed.factory).unwrap(), 0);
    assert!(fake::requests(&bed.endpoint).is_empty());
}

/// A conversation of `old` compacted turns (each a user message and an answer with a large replay, summarized through
/// the last of them) and then the same three active turns. Every fifth old message is left unflagged, as a row the
/// range alone must keep out. Out: its id.
fn lifetime(bed: &Bed, key: &str, old: usize) -> String {
    let facade = &bed.facade;
    let conversation_id = format!("conv-{key}");
    row(
        facade,
        CONVERSATION,
        &[
            ("conversationId", &conversation_id),
            ("userId", USER),
            ("agentId", "assist"),
            ("statusId", "AgcActive"),
            ("lastMessageSeq", "0"),
        ],
    );
    let mut through = None;
    for turn in 0..old {
        for (role, text) in [
            ("user", format!("old question {turn}")),
            ("assistant", format!("old answer {turn}")),
        ] {
            let id = step::append_message(
                facade,
                &conversation_id,
                None,
                role,
                (role == "user").then_some(USER),
                None,
                &[step::Part::text(&text)],
                None,
                None,
            )
            .unwrap();
            let mut message = facade
                .find(MESSAGE)
                .unwrap()
                .eq("agentMessageId", Value::string(&id))
                .one()
                .unwrap()
                .unwrap();
            through = int_of(&message, "messageSeq");
            if role == "assistant" {
                message.set("replayJson", Value::string("x".repeat(4000)));
            }
            if through.unwrap_or(0) % 5 != 0 {
                message.set("compacted", Value::string("Y"));
            }
            message.update(facade).unwrap();
        }
    }
    if let Some(through) = through {
        let mut conversation = facade
            .find(CONVERSATION)
            .unwrap()
            .eq("conversationId", Value::string(&conversation_id))
            .one()
            .unwrap()
            .unwrap();
        conversation.set("compactedThroughSeq", Value::I64(through));
        conversation.set("compactionSummary", Value::string("The user asked old questions."));
        conversation.update(facade).unwrap();
    }
    for turn in 0..3 {
        for (role, text) in [
            ("user", format!("question {turn}")),
            ("assistant", format!("answer {turn}")),
        ] {
            step::append_message(
                facade,
                &conversation_id,
                None,
                role,
                (role == "user").then_some(USER),
                None,
                &[step::Part::text(&text)],
                None,
                None,
            )
            .unwrap();
        }
    }
    conversation_id
}

/// The message rows a step reads for the conversation, and their bytes (every field as text).
fn active_read(bed: &Bed, conversation_id: &str) -> (usize, usize) {
    let through = bed
        .facade
        .find(CONVERSATION)
        .unwrap()
        .eq("conversationId", Value::string(conversation_id))
        .one()
        .unwrap()
        .and_then(|row| int_of(&row, "compactedThroughSeq"));
    let rows = bed
        .facade
        .find(MESSAGE)
        .unwrap()
        .condition(crate::window::active_messages(conversation_id, through))
        .list()
        .unwrap();
    let bytes = rows
        .values()
        .iter()
        .map(|row| {
            ["role", "replayJson", "metadataJson", "compacted", "tokenCount"]
                .iter()
                .map(|field| text_of(row, field).map_or(0, |text| text.len()))
                .sum::<usize>()
        })
        .sum();
    (rows.values().len(), bytes)
}

/// HL-013: the history a step builds reads the active window only, by the message sequence: the same rows and bytes,
/// and the same messages sent, for a conversation one turn long and one of hundreds of compacted turns.
#[test]
fn a_step_reads_only_the_active_window_whatever_the_conversations_lifetime() {
    let bed = bed("lifetime");
    let _entered = bed.ctx.enter();
    let short = lifetime(&bed, "short", 1);
    let long = lifetime(&bed, "long", 200);
    assert_eq!(active_read(&bed, &short), active_read(&bed, &long));
    assert_eq!(active_read(&bed, &long).0, 6);
    let (short_history, long_history) = (
        crate::window::load(&bed.facade, &short).unwrap(),
        crate::window::load(&bed.facade, &long).unwrap(),
    );
    assert_eq!(short_history.messages(), long_history.messages());
    assert_eq!(long_history.entries.len(), 6);
    assert_eq!(long_history.summary.as_deref(), Some("The user asked old questions."));
    // the reference check reads the same window, and the summary for what it covers
    let seen = |conversation_id: &str| step::seen_references(&bed.facade, conversation_id).unwrap();
    assert_eq!(seen(&short), seen(&long));
}

#[test]
fn an_external_runs_reported_turns_are_priced_rolled_up_once_and_its_budget_requests_a_cancel() {
    let bed = bed("external-usage");
    for (run_id, harness) in [("external-usage", Some("steward-t3")), ("native-usage", None)] {
        let mut fields = vec![
            ("agentRunId", run_id),
            ("userId", USER),
            ("statusId", "AgrWorking"),
            ("maxCost", "0.01"),
        ];
        if let Some(harness) = harness {
            fields.push(("externalHarnessId", harness));
        }
        row(&bed.facade, RUN, &fields);
    }
    let turn = |seq: i64, model: &str| external::ExternalStep {
        seq,
        model: Some(model.to_string()),
        usage: crate::usage::Usage {
            input: 1000,
            output: 500,
            ..crate::usage::Usage::default()
        },
        ..external::ExternalStep::default()
    };
    // the provider's model name finds the model: (1000 × 2 + 500 × 8) / 1M
    let first = external::record_usage(&bed.factory, "external-usage", &[turn(1, "fake-1")]).unwrap();
    assert_eq!(first.cost, rust_decimal::Decimal::new(6, 3));
    assert_eq!(first.exhausted, None);
    assert!(!first.cancel_requested);
    // the first turn again (a later poll) replaces its step; the second, by model id, passes the budget
    let second = external::record_usage(
        &bed.factory,
        "external-usage",
        &[turn(1, "fake-1"), turn(2, &bed.endpoint), turn(3, "mystery-model")],
    )
    .unwrap();
    assert_eq!(second.step_count, 3);
    assert_eq!(second.input_tokens, 3000);
    assert_eq!(second.cost, rust_decimal::Decimal::new(12, 3));
    assert_eq!(second.exhausted, Some(context::Exhausted::Cost));
    assert!(second.cancel_requested);
    assert_eq!(second.unpriced, vec!["mystery-model".to_string()]);
    let run = run_row(&bed, "external-usage");
    assert_eq!(crate::flag_of(&run, "cancelRequested"), Some(true));
    assert_eq!(crate::int_of(&run, "inputTokens"), Some(3000));
    assert_eq!(crate::int_of(&run, "stepCount"), Some(3));
    assert!(crate::text_of(&run, "statusReason").unwrap().contains("cost budget"));
    // the native engine records its own runs' usage
    assert!(external::record_usage(&bed.factory, "native-usage", &[turn(1, "fake-1")]).is_err());
}

/// SEC-AI-90: each step checks what `start_run` and its callers check at the start, so a paused run whose agent was
/// disabled, or whose user lost `AgentUse`, ends when it is resumed instead of reading as the user and calling the model.
#[test]
fn a_run_whose_agent_is_disabled_or_whose_user_lost_agent_use_ends_at_its_next_step() {
    let bed = bed("standing");
    let _entered = bed.ctx.enter();
    let ask = || tools(vec![tool("a1", "test_ask", json!({"key": "color"}))]);
    fake::script(&bed.endpoint, vec![ask(), ask()]);
    let paused = || {
        let started = start_run(&bed.factory, &request("Ask me")).unwrap();
        assert_eq!(
            wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
            RunState::InputRequired
        );
        started.run_id
    };
    let (first, second) = (paused(), paused());
    let ended = |run_id: &str, code: &str| {
        submit_input(&bed.factory, run_id, USER, "answer", "blue", None).unwrap();
        assert_eq!(wait_for(&bed.factory, run_id, WAIT).unwrap(), RunState::Failed);
        assert_eq!(text_of(&run_row(&bed, run_id), "errorCode").as_deref(), Some(code));
    };
    let mut agent = bed
        .facade
        .find("moqui.agent.AgentDefinition")
        .unwrap()
        .eq("agentId", Value::string("assist"))
        .one()
        .unwrap()
        .unwrap();
    agent.set("disabled", Value::string("Y"));
    agent.update(&bed.facade).unwrap();
    ended(&first, "agent_disabled");
    agent.set("disabled", Value::string("N"));
    agent.update(&bed.facade).unwrap();
    let mut member = bed
        .facade
        .find("moqui.security.UserGroupMember")
        .unwrap()
        .eq("userId", Value::string(USER))
        .one()
        .unwrap()
        .unwrap();
    member.set("thruDate", Value::string("1265184000001"));
    member.update(&bed.facade).unwrap();
    ended(&second, "not_permitted");
    assert_eq!(
        fake::requests(&bed.endpoint).len(),
        2,
        "no model call after either resume"
    );
}

/// Whom an agent is offered to (`usePermissionId`): to anyone else a start answers as for an agent that is not there,
/// and a grant withdrawn ends the run at its next step. Runs that another agent, a trigger as a service account, or a
/// call's request for a presenter start ask nothing of whom they run as.
#[test]
fn an_agent_is_offered_to_those_its_permission_names_and_a_grant_withdrawn_ends_the_run() {
    let bed = bed("offered");
    let _entered = bed.ctx.enter();
    let mut agent = bed
        .facade
        .find("moqui.agent.AgentDefinition")
        .unwrap()
        .eq("agentId", Value::string("assist"))
        .one()
        .unwrap()
        .unwrap();
    agent.set("usePermissionId", Value::string("TestOffer"));
    agent.set("surfaces", Value::string("drawer,job,presenter"));
    agent.set("runAsUserId", Value::string("svc.offer"));
    agent.update(&bed.facade).unwrap();
    let why = |request: StartRequest| match start_run(&bed.factory, &request) {
        Ok(started) => panic!("started {}", started.run_id),
        Err(error) => error.to_string(),
    };
    let unknown = why(StartRequest {
        agent_id: "nothing".to_string(),
        ..request("Go")
    });
    let not_offered = why(StartRequest {
        agent_id: "assist".to_string(),
        ..request("Go")
    });
    assert_eq!(not_offered, unknown.replace("nothing", "assist"));

    // one who asks for a presenter in a call need not be one who may pick it for the call
    fake::script(&bed.endpoint, vec![fake::Reply::text("Presented.")]);
    let presented = start_run(
        &bed.factory,
        &StartRequest {
            surface: Surface::Presenter,
            ..request("Show the page")
        },
    )
    .unwrap();
    assert_eq!(
        wait_for(&bed.factory, &presented.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    assert!(offer_asked(Surface::Drawer, None, || false) && offer_asked(Surface::Job, None, || false));
    assert!(!offer_asked(Surface::Presenter, None, || false), "a presenter's");
    assert!(!offer_asked(Surface::Drawer, Some("R1"), || false), "a worker's");
    assert!(!offer_asked(Surface::Job, None, || true), "a service account's");
    let by_trigger = |by_trigger: bool| StartRequest {
        user_id: "svc.offer".to_string(),
        surface: Surface::Job,
        by_trigger,
        defer_submit: true,
        ..request("Go")
    };
    row(
        &bed.facade,
        "moqui.security.UserAccount",
        &[("userId", "svc.offer"), ("username", "svc.offer")],
    );
    assert_eq!(why(by_trigger(false)), not_offered, "only the trigger says so");
    start_run(&bed.factory, &by_trigger(true)).unwrap();

    // held: it starts, and withdrawn while it waits for the user it ends
    crate::run::test_support::grant(&bed.facade, USER, "TestOffer");
    fake::script(
        &bed.endpoint,
        vec![tools(vec![tool("a1", "test_ask", json!({"key": "color"}))])],
    );
    let started = start_run(&bed.factory, &request("Ask me")).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::InputRequired
    );
    let mut member = bed
        .facade
        .find("moqui.security.UserGroupMember")
        .unwrap()
        .eq("userGroupId", Value::string("TEST_TestOffer"))
        .one()
        .unwrap()
        .unwrap();
    member.set("thruDate", Value::string("1265184000001"));
    member.update(&bed.facade).unwrap();
    submit_input(&bed.factory, &started.run_id, USER, "answer", "blue", None).unwrap();
    assert_eq!(wait_for(&bed.factory, &started.run_id, WAIT).unwrap(), RunState::Failed);
    assert_eq!(
        text_of(&run_row(&bed, &started.run_id), "errorCode").as_deref(),
        Some("no_agent")
    );
}

/// SEC-AI-90: a trigger's run is exempt from `AgentUse` only when it runs as an agent's own account (a `runAsUserId`
/// or `chatUserId`); a trigger that runs as a person is held to theirs. A user made external after a run started ends
/// it at its next step.
#[test]
fn a_trigger_run_is_exempt_only_as_an_agents_account_and_an_external_user_ends_a_run() {
    let bed = bed("trigger-standing");
    let _entered = bed.ctx.enter();
    for user in ["svc.user", "person.user", "ext.user", "sam.user"] {
        row(
            &bed.facade,
            "moqui.security.UserAccount",
            &[("userId", user), ("username", user)],
        );
    }
    grant_agent_use(&bed.facade, "ext.user");
    grant_agent_use(&bed.facade, "sam.user");
    row(
        &bed.facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "helper"),
            ("agentName", "Helper"),
            ("featureId", "assist"),
            ("surfaces", "job"),
            ("runAsUserId", "svc.user"),
        ],
    );
    // started as a trigger starts its run, with the trigger noted on the run before it is submitted
    let run = |user: &str, trigger: bool| {
        fake::script(&bed.endpoint, vec![fake::Reply::text("Done.")]);
        let started = start_run(
            &bed.factory,
            &StartRequest {
                defer_submit: true,
                user_id: user.to_string(),
                ..request("Go")
            },
        )
        .unwrap();
        if trigger {
            let mut row = run_row(&bed, &started.run_id);
            row.set("triggerId", Value::string("TRIGGER_1"));
            row.update(&bed.facade).unwrap();
        }
        if user == "ext.user" {
            crate::run::test_support::grant(&bed.facade, user, "EXTERNAL_USER");
        }
        if user == "sam.user" {
            crate::run::test_support::grant(&bed.facade, user, moqui_core::user::GUARDED_ACCOUNT);
        }
        submit_started(&bed.factory, &started).unwrap();
        let state = wait_for(&bed.factory, &started.run_id, WAIT).unwrap();
        (state, text_of(&run_row(&bed, &started.run_id), "errorCode"))
    };
    assert_eq!(run("svc.user", true), (RunState::Completed, None), "an agent's account");
    assert_eq!(
        run("person.user", true),
        (RunState::Failed, Some("not_permitted".to_string())),
        "a trigger that runs as a person without AgentUse"
    );
    assert_eq!(
        run("ext.user", false),
        (RunState::Failed, Some("not_permitted".to_string())),
        "a user made external"
    );
    assert_eq!(
        run("sam.user", false),
        (RunState::Failed, Some("not_permitted".to_string())),
        "a user made a guarded account"
    );
    // and one who is starts none
    let refused = start_run(
        &bed.factory,
        &StartRequest {
            user_id: "sam.user".to_string(),
            ..request("Go")
        },
    )
    .unwrap_err();
    assert!(refused.to_string().contains("not available to this user"), "{refused}");
}

/// SEC-AI-91: a step that fails for an error of its own (here, a run whose user does not exist) ends the run with a fixed
/// text and the run's id: the error's own text stays in the server log, out of the run's row and its events.
#[test]
fn a_steps_internal_error_text_is_not_stored_or_sent() {
    let bed = bed("internal");
    let _entered = bed.ctx.enter();
    {
        let _authz = bed.ctx.disable_authz();
        let mut run = bed.facade.make_value(RUN).unwrap();
        for (field, value) in [
            ("agentRunId", "INTERNAL_RUN"),
            ("conversationId", "INTERNAL_CONV"),
            ("agentId", "assist"),
            ("userId", "NO_SUCH_USER_7QX"),
            ("surfaceEnumId", Surface::Drawer.enum_id()),
            ("statusId", RunState::Submitted.status_id()),
        ] {
            run.set(field, Value::string(value));
        }
        run.create(&bed.facade).unwrap();
    }
    step::run_step(&bed.factory, "INTERNAL_RUN");
    let row = run_row(&bed, "INTERNAL_RUN");
    assert_eq!(text_of(&row, "errorCode").as_deref(), Some("step_failed"));
    let shown = [text_of(&row, "errorText"), text_of(&row, "statusReason")];
    for text in shown.iter().flatten() {
        assert_eq!(text, &step::step_failure_text("INTERNAL_RUN"));
        assert!(!text.contains("NO_SUCH_USER_7QX"), "{text}");
    }
    let events = bed
        .facade
        .find("moqui.agent.AgentRunEvent")
        .unwrap()
        .eq("agentRunId", Value::string("INTERNAL_RUN"))
        .disable_authz()
        .list()
        .unwrap();
    for event in events.values() {
        let payload = text_of(event, "payloadJson").unwrap_or_default();
        assert!(!payload.contains("NO_SUCH_USER_7QX"), "{payload}");
    }
}

#[test]
fn a_conversation_started_on_a_mapped_screen_carries_its_domain_and_one_elsewhere_its_agents_only() {
    let bed = bed("screen-domain");
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        "moqui.agent.AgentScreenDomain",
        &[("screenPath", "/apps/marble/Order"), ("domain", "sales")],
    );
    bed.facade
        .find("moqui.agent.AgentDefinition")
        .unwrap()
        .eq("agentId", Value::string("assist"))
        .update_all([("constitutionDomains".to_string(), Value::string("dev"))])
        .unwrap();
    let domains_of = |path: Option<&str>| {
        fake::script(&bed.endpoint, vec![fake::Reply::text("Hi.")]);
        let mut asked = request("Hello");
        asked.screen_state = path.map(|path| serde_json::from_value(json!({"path": path})).unwrap());
        let started = start_run(&bed.factory, &asked).unwrap();
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap();
        bed.facade
            .find(CONVERSATION)
            .unwrap()
            .eq("conversationId", Value::string(&started.conversation_id))
            .one()
            .unwrap()
            .and_then(|row| text_of(&row, "constitutionDomains"))
    };
    assert_eq!(
        domains_of(Some("/qapps/marble/Order/OrderDetail?orderId=1")).as_deref(),
        Some("dev,sales")
    );
    assert_eq!(
        domains_of(Some("/apps/marble/OrderX")).as_deref(),
        Some("dev"),
        "a prefix is a whole path segment"
    );
    assert_eq!(domains_of(None).as_deref(), Some("dev"));
}

#[test]
fn a_small_model_reads_a_rule_of_its_runs_constitution_with_the_rule_tool() {
    let bed = bed("rule-tool");
    let _entered = bed.ctx.enter();
    fake::script(
        &bed.endpoint,
        vec![
            tools(vec![tool(
                "r1",
                "run_tool",
                json!({"name": "rule", "parameters": {"id": "C01"}}),
            )]),
            fake::Reply::text("Read it."),
        ],
    );
    let started = start_run(&bed.factory, &request("What does the first rule say?")).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    let sent = fake::requests(&bed.endpoint);
    assert!(sent[0].to_string().contains("run_tool rule"), "the compact section");
    let result = sent[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["role"] == "tool")
        .map(|message| message["text"].as_str().unwrap_or_default().to_string())
        .unwrap_or_default();
    assert!(result.starts_with("C01 — "), "{result}");
}
