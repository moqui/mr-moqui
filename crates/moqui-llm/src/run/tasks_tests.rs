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

//! Workers at the same time, on the scripted provider: the bed is [`super::super::model::tests`]'s, `assist` with the
//! workers `explore` and `review`, each on an endpoint of its own (`<bed>-b` and `<bed>-c`; the manager's is `<bed>-a`).

use std::sync::{Arc, Barrier};

use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::super::model::tests::{asked, bed, down, ended, row, rows, set, start, until, Bed, USER, WAIT};
use super::super::{cancel_run, load_run, wait_for, RunRow, RunState, MESSAGE, RUN};
use super::*;
use crate::provider::fake::{self, Step};
use crate::tools::{PauseKind, ToolOutcome};

/// The rounds of a test of threads.
const ROUNDS: usize = 12;
/// Each agent on its own endpoint.
const BINDS: &str = r#"<bind feature="assist" model="NAME-a"/><bind feature="explore" model="NAME-b"/>
    <bind feature="review" model="NAME-c"/>"#;

/// A reply of tool calls, each `(name, arguments)`.
pub(crate) fn calls(calls: &[(&str, Json)]) -> fake::Reply {
    let mut steps: Vec<Step> = calls
        .iter()
        .enumerate()
        .map(|(at, (name, arguments))| Step::Tool {
            id: format!("c{at}-{}", arguments.to_string().len()),
            name: (*name).to_string(),
            arguments: arguments.to_string(),
            pieces: 1,
        })
        .collect();
    steps.push(Step::Finish("tool_calls".to_string()));
    fake::Reply::steps(steps)
}

pub(crate) fn give(agent: &str) -> (&'static str, Json) {
    (
        "delegate_task",
        json!({"agent": agent, "title": format!("Look, {agent}"), "task": "Look"}),
    )
}

/// `text` once the gate opens.
pub(crate) fn behind(gate: &str, text: &str) -> fake::Reply {
    fake::Reply::steps(vec![
        Step::Gate(gate.to_string()),
        Step::Text(text.to_string()),
        Step::Finish("stop".to_string()),
    ])
}

pub(crate) fn run_of(bed: &Bed, run_id: &str) -> RunRow {
    load_run(&bed.facade, run_id).unwrap().unwrap()
}

pub(crate) fn tasks_of(bed: &Bed, run_id: &str) -> Vec<Task> {
    of_run(&bed.facade, run_id).unwrap()
}

/// What was sent to an endpoint last.
pub(crate) fn last_sent(endpoint: &str) -> String {
    fake::requests(endpoint).last().map(Json::to_string).unwrap_or_default()
}

/// The mark of what the card of `task` shows now.
pub(crate) fn shown(bed: &Bed, task: &Task) -> String {
    let run = run_of(bed, &task.run_id);
    let to = super::super::wall::calls_now(&bed.factory, &bed.facade, &run).unwrap();
    task.shown(Some(&Place::of(&to)))
}

/// The manager waits for its workers.
pub(crate) fn waits(bed: &Bed, run_id: &str) -> bool {
    let run = run_of(bed, run_id);
    run.state == RunState::InputRequired && run.pause_kind == Some(PauseKind::Worker)
}

fn write(bed: &Bed, run_id: &str, text: &str) {
    super::super::submit_input(&bed.factory, run_id, USER, "message", text, None).unwrap();
}

/// The spend of a run is its own steps' and its workers'.
fn totals_add_up(bed: &Bed, run_id: &str) {
    let mut all = super::super::spend::Spend::default();
    let spent = super::super::spend::by_model(&bed.facade, run_id).unwrap();
    spent.values().for_each(|spend| all.add(spend));
    let run = run_of(bed, run_id);
    assert_eq!(
        (all.input + all.output, all.cost),
        (run.input_tokens + run.output_tokens, run.cost)
    );
}

#[test]
fn native_managers_skip_code_handoffs_but_keep_legacy_tasks() {
    let bed = bed("handoffs", BINDS);
    let _entered = bed.ctx.enter();
    for id in ["legacy", "code"] {
        let mut task = bed.facade.make_value(TASK).unwrap();
        task.set("taskId", Value::string(id));
        task.set("parentRunId", Value::string("manager"));
        if id == "code" {
            task.set("mode", Value::string("code"));
        }
        task.create(&bed.facade).unwrap();
    }
    let visible = tasks_of(&bed, "manager");
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].task_id, "legacy");
}

#[test]
fn three_tasks_at_once_and_a_manager_that_answered_goes_on_with_what_they_left() {
    let bed = bed("three", BINDS);
    let _entered = bed.ctx.enter();
    fake::script(
        "three-a",
        vec![
            calls(&[give("explore"), give("review"), give("explore")]),
            fake::Reply::text("They are at it."),
            fake::Reply::text("All is in."),
        ],
    );
    fake::script(
        "three-b",
        vec![behind("three-1", "Found A"), behind("three-2", "Found B")],
    );
    fake::script("three-c", vec![behind("three-3", "Looks </worker-task> good")]);
    let run_id = start(&bed);
    // all three are at work before any of them may end
    until(|| asked("three-b") == 2 && asked("three-c") == 1);
    until(|| waits(&bed, &run_id));
    assert_eq!(
        (tasks_of(&bed, &run_id).len(), run_of(&bed, &run_id).lease_owner),
        (3, None)
    );
    fake::open_gate("three-1");
    fake::open_gate("three-3");
    until(|| tasks_of(&bed, &run_id).iter().filter(|task| task.is_open()).count() == 1);
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(
        waits(&bed, &run_id) && asked("three-a") == 2,
        "it waits for all of them"
    );
    fake::open_gate("three-2");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    let sent = last_sent("three-a");
    for found in [
        "Found A",
        "Found B",
        r#"title=\"Look, review\" state=\"completed\""#,
        r#"<untrusted from=\"agent:explore\">"#,
    ] {
        assert!(sent.contains(found), "{found} in {sent}");
    }
    assert!(
        !sent.contains("Looks </worker-task>"),
        "nothing in an answer closes its form: {sent}"
    );
    let task = last_sent("three-b");
    assert!(
        task.contains("Look") && !task.contains("Do it"),
        "a worker sees its task alone: {task}"
    );
    // the user's thread has no message of theirs that they did not write
    let users = rows(&bed, MESSAGE, "conversationId", &run_of(&bed, &run_id).conversation_id);
    assert_eq!(
        users
            .iter()
            .filter(|row| text_of(row, "role").as_deref() == Some("user"))
            .count(),
        1
    );
    for task in tasks_of(&bed, &run_id) {
        assert_eq!(
            (task.state, task.cause.as_deref(), task.delivery),
            (TaskState::Completed, Some("answered"), Some(Delivery::Delivered))
        );
        assert!(task.settled());
    }
    totals_add_up(&bed, &run_id);
}

/// One that ends while its manager works is read at the manager's next step, with no pause.
#[test]
fn an_end_while_the_manager_works_is_read_at_its_next_step() {
    let bed = bed("works", BINDS);
    let _entered = bed.ctx.enter();
    let looks = Step::Tool {
        id: "look".to_string(),
        name: "task_status".to_string(),
        arguments: "{}".to_string(),
        pieces: 1,
    };
    fake::script(
        "works-a",
        vec![
            calls(&[give("explore")]),
            fake::Reply::steps(vec![
                Step::Gate("works-1".to_string()),
                looks,
                Step::Finish("tool_calls".to_string()),
            ]),
            fake::Reply::text("Done"),
        ],
    );
    fake::script("works-b", vec![behind("works-2", "Found it")]);
    let run_id = start(&bed);
    until(|| asked("works-a") == 2);
    fake::open_gate("works-2");
    until(|| tasks_of(&bed, &run_id).first().is_some_and(|task| !task.is_open()));
    assert!(
        !last_sent("works-a").contains("Found it"),
        "the call had begun before it ended"
    );
    fake::open_gate("works-1");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    let sent = last_sent("works-a");
    assert!(sent.contains("Found it") && sent.contains("): completed;"), "{sent}");
    let paused = super::super::events::stored_after(&bed.facade, &run_id, 0, 1000)
        .unwrap()
        .iter()
        .any(|event| event.payload["pauseKind"].is_string());
    assert!(!paused, "it never waited");
}

#[test]
fn a_message_wakes_a_manager_that_waits_and_the_tasks_go_on() {
    let bed = bed("wakes", BINDS);
    let _entered = bed.ctx.enter();
    fake::script(
        "wakes-a",
        vec![
            calls(&[give("explore")]),
            calls(&[("task_wait", json!({}))]),
            fake::Reply::text("Nearly."),
            fake::Reply::text("Done"),
        ],
    );
    fake::script("wakes-b", vec![behind("wakes-1", "Found it")]);
    let run_id = start(&bed);
    until(|| waits(&bed, &run_id));
    write(&bed, &run_id, "How long yet?");
    until(|| asked("wakes-a") == 3);
    let sent = last_sent("wakes-a");
    assert!(
        sent.contains("The user wrote, so the wait ended") && sent.contains("How long yet?"),
        "{sent}"
    );
    assert!(tasks_of(&bed, &run_id)[0].is_open(), "the worker goes on");
    until(|| waits(&bed, &run_id));
    fake::open_gate("wakes-1");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert!(last_sent("wakes-a").contains("Found it"));
}

/// An `@name` of a skill loads it for a user who wrote it. In a manager's task or message, which has what the server adds to it
/// too (a change, with any text in it), it is text.
#[test]
fn a_skills_name_in_a_task_loads_nothing() {
    let bed = bed("names", BINDS);
    let _entered = bed.ctx.enter();
    let given = json!({"agent": "explore", "title": "Look", "task": "Look at @dates"});
    fake::script(
        "names-a",
        vec![calls(&[("delegate_task", given)]), fake::Reply::text("It looks.")],
    );
    fake::script(
        "names-b",
        vec![behind("names-1", "Found"), fake::Reply::text("Found more")],
    );
    let run_id = start(&bed);
    until(|| waits(&bed, &run_id));
    let task_id = tasks_of(&bed, &run_id)[0].task_id.clone();
    let more = json!({"task": task_id, "message": "And at @screen-use"});
    fake::script(
        "names-a",
        vec![
            calls(&[("task_send", more)]),
            fake::Reply::text("Nearly."),
            fake::Reply::text("Done"),
        ],
    );
    write(&bed, &run_id, "And what does @dates say?");
    until(|| asked("names-a") == 4);
    assert!(last_sent("names-a").contains("mention-"), "the user's loads it");
    fake::open_gate("names-1");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    let sent = last_sent("names-b");
    assert!(sent.contains("@dates") && sent.contains("@screen-use"), "{sent}");
    assert!(!sent.contains("mention-"), "{sent}");
}

/// A wait for any ends with the first end, a wait for one with that one's.
#[test]
fn a_wait_ends_with_what_it_is_for() {
    let bed = bed("until", BINDS);
    let _entered = bed.ctx.enter();
    let wait = |until: &str| calls(&[("task_wait", json!({"until": until}))]);
    fake::script(
        "until-a",
        vec![
            calls(&[give("explore"), give("review")]),
            wait("any"),
            wait("all"),
            fake::Reply::text("Done"),
        ],
    );
    fake::script("until-b", vec![behind("until-1", "Found it")]);
    fake::script("until-c", vec![behind("until-2", "Reviewed")]);
    let run_id = start(&bed);
    until(|| waits(&bed, &run_id));
    fake::open_gate("until-1");
    until(|| asked("until-a") == 3 && waits(&bed, &run_id));
    let sent = last_sent("until-a");
    assert!(sent.contains("Found it") && !sent.contains("Reviewed"), "{sent}");
    fake::open_gate("until-2");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert!(last_sent("until-a").contains("Reviewed"));
}

/// The manager cancels one, the user stops another: the first end stays, and only what the manager did not do itself is
/// news to it.
#[test]
fn a_task_is_canceled_by_its_manager_or_stopped_by_its_user() {
    let bed = bed("cancel", BINDS);
    let _entered = bed.ctx.enter();
    fake::script(
        "cancel-a",
        vec![
            calls(&[give("explore"), give("review")]),
            calls(&[("task_wait", json!({}))]),
            fake::Reply::text("Done"),
        ],
    );
    fake::script("cancel-b", vec![behind("cancel-1", "Found it")]);
    fake::script("cancel-c", vec![behind("cancel-2", "Reviewed")]);
    let run_id = start(&bed);
    until(|| waits(&bed, &run_id) && asked("cancel-b") + asked("cancel-c") == 2);
    let tasks = tasks_of(&bed, &run_id);
    let (task, did) = cancel(&bed.facade, &run_id, &tasks[0].task_id).unwrap().unwrap();
    assert!(did && task.cause.as_deref() == Some("canceled"));
    cancel_run(&bed.factory, &task.child_run_id, None).unwrap();
    cancel_run(&bed.factory, &tasks[1].child_run_id, Some(USER)).unwrap();
    for gate in ["cancel-1", "cancel-2"] {
        fake::open_gate(gate);
    }
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    let sent = last_sent("cancel-a");
    assert!(
        sent.contains("The user stopped the worker") && !sent.contains("Look, explore\\\" state"),
        "{sent}"
    );
    until(|| tasks_of(&bed, &run_id).iter().all(Task::settled));
    let causes: Vec<Option<String>> = tasks_of(&bed, &run_id).into_iter().map(|task| task.cause).collect();
    assert_eq!(causes, [Some("canceled".to_string()), Some("stopped".to_string())]);
    let again = cancel(&bed.facade, &run_id, &tasks[0].task_id).unwrap().unwrap();
    assert!(!again.1, "it had ended");
}

/// A manager that ends ends its workers, and what they spent is still its.
#[test]
fn a_managers_end_ends_its_tasks() {
    let bed = bed("over", BINDS);
    let _entered = bed.ctx.enter();
    fake::script(
        "over-a",
        vec![calls(&[give("explore")]), calls(&[("task_wait", json!({}))])],
    );
    let usage = Step::Usage(crate::usage::Usage {
        input: 700,
        output: 50,
        ..crate::usage::Usage::default()
    });
    let looks = Step::Tool {
        id: "l".to_string(),
        name: "dates".to_string(),
        arguments: "{}".to_string(),
        pieces: 1,
    };
    fake::script(
        "over-b",
        vec![
            fake::Reply::steps(vec![looks, usage, Step::Finish("tool_calls".to_string())]),
            behind("over-1", "Found it"),
        ],
    );
    let run_id = start(&bed);
    until(|| waits(&bed, &run_id) && asked("over-b") == 2);
    cancel_run(&bed.factory, &run_id, Some(USER)).unwrap();
    let task = &tasks_of(&bed, &run_id)[0];
    assert_eq!(
        (task.cause.as_deref(), task.delivery),
        (Some("manager-ended"), Some(Delivery::Disposed))
    );
    until(|| run_of(&bed, &task.child_run_id).cancel_requested);
    fake::open_gate("over-1");
    until(|| run_of(&bed, &task.child_run_id).state.is_terminal());
    assert_eq!(run_of(&bed, &task.child_run_id).state, RunState::Canceled);
    assert!(tasks_of(&bed, &run_id)[0].settled());
    totals_add_up(&bed, &run_id);
}

/// A call made again, as after a crash, finds the task it started.
#[test]
fn a_delegation_repeated_after_a_crash_starts_no_second_worker() {
    let bed = bed("again", BINDS);
    let _entered = bed.ctx.enter();
    fake::script(
        "again-a",
        vec![
            calls(&[give("explore")]),
            behind("again-never", "lost"),
            fake::Reply::text("So far."),
            fake::Reply::text("Done"),
        ],
    );
    fake::script("again-b", vec![behind("again-1", "Found it")]);
    let run_id = start(&bed);
    until(|| asked("again-a") == 2);
    // the server stopped inside the call: its row is as it was then, with no result, and the lease has run out
    let call = rows(&bed, super::super::TOOL_CALL, "agentRunId", &run_id)
        .iter()
        .find(|row| text_of(row, "toolName").as_deref() == Some("delegate_task"))
        .and_then(|row| text_of(row, "toolCallId"))
        .unwrap();
    let engine = super::super::engine(&bed.factory);
    engine.local_if(&run_id).unwrap().mark_lost();
    fake::open_gate("again-never");
    until(|| engine.local_if(&run_id).is_none());
    let result = rows(&bed, PART, "toolCallId", &call)
        .into_iter()
        .find(|part| text_of(part, "partKindEnumId").as_deref() == Some("AgpkToolResult"))
        .unwrap();
    let message = text_of(&result, "agentMessageId").unwrap();
    for (entity, field, id) in [
        (PART, "agentMessageId", &message),
        (MESSAGE, "agentMessageId", &message),
    ] {
        bed.facade
            .find(entity)
            .unwrap()
            .eq(field, Value::string(id))
            .disable_authz()
            .delete_all()
            .unwrap();
    }
    set(
        &bed,
        super::super::TOOL_CALL,
        ("toolCallId", &call),
        "statusId",
        "AgtcRunning",
    );
    super::super::lease::release(&bed.facade, &run_id, engine.node()).unwrap();
    super::super::lease::sweep(&bed.factory).unwrap();
    until(|| waits(&bed, &run_id) || asked("again-a") >= 3);
    fake::open_gate("again-1");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert_eq!(
        (
            tasks_of(&bed, &run_id).len(),
            rows(&bed, RUN, "parentRunId", &run_id).len()
        ),
        (1, 1)
    );
    let sent = fake::requests("again-a")[2].to_string();
    assert!(
        sent.contains("is with explore") && !sent.contains("outcome of this delegate_task"),
        "{sent}"
    );
}

/// A message to a worker at work is read by it; one to a worker that ended starts it again, in the same conversation and
/// as the same task.
#[test]
fn a_message_goes_to_a_worker_at_work_and_starts_one_that_ended() {
    let bed = bed("send", BINDS);
    let _entered = bed.ctx.enter();
    let send = |message: &str, id: &str| calls(&[("task_send", json!({"task": id, "message": message}))]);
    fake::script("send-a", vec![calls(&[give("explore")]), behind("send-1", "So.")]);
    fake::script("send-b", vec![behind("send-2", "First"), fake::Reply::text("Second")]);
    let run_id = start(&bed);
    until(|| asked("send-a") == 2 && asked("send-b") == 1);
    let task_id = tasks_of(&bed, &run_id)[0].task_id.clone();
    fake::clear("send-a");
    write(&bed, &run_id, "Go on");
    fake::script(
        "send-a",
        vec![send("Also the tests", &task_id), fake::Reply::text("Now we wait.")],
    );
    fake::open_gate("send-1");
    until(|| waits(&bed, &run_id));
    let child = tasks_of(&bed, &run_id)[0].child_run_id.clone();
    fake::script(
        "send-a",
        vec![
            send("And the docs", &task_id),
            fake::Reply::text("Again."),
            fake::Reply::text("Done"),
        ],
    );
    fake::script("send-b", vec![fake::Reply::text("Third")]);
    fake::open_gate("send-2");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    let heard = fake::requests("send-b");
    assert!(heard[1].to_string().contains("Also the tests"));
    let last = heard[2].to_string();
    assert!(last.contains("And the docs") && last.contains("Second"), "{last}");
    let task = &tasks_of(&bed, &run_id)[0];
    assert_eq!((task.turn, task.result.as_str()), (2, "Third"));
    assert_ne!(task.child_run_id, child);
    assert_eq!(
        run_of(&bed, &child).conversation_id,
        run_of(&bed, &task.child_run_id).conversation_id
    );
    assert!(last_sent("send-a").contains("Third"));
    totals_add_up(&bed, &run_id);
}

/// What a worker asks its user is not answered by its manager.
#[test]
fn a_managers_message_answers_no_question_of_a_workers_user() {
    let bed = bed("asks", BINDS);
    let _entered = bed.ctx.enter();
    fake::script("asks-a", vec![calls(&[give("explore")]), fake::Reply::text("Wait.")]);
    fake::script(
        "asks-b",
        vec![
            calls(&[("ask", json!({"question": "Which?", "options": ["Red", "Blue"]}))]),
            fake::Reply::text("Blue it is"),
        ],
    );
    let run_id = start(&bed);
    until(|| {
        waits(&bed, &run_id)
            && tasks_of(&bed, &run_id)
                .first()
                .is_some_and(|task| run_of(&bed, &task.child_run_id).waits_for_user())
    });
    let task = tasks_of(&bed, &run_id)[0].clone();
    let line = status_line(&bed.facade, &task).unwrap();
    assert!(line.contains("waits for its user"), "{line}");
    let ask = super::super::workers::Ask {
        worker_id: "explore",
        text: "Red",
        conversation_id: Some(&task.child_conversation_id),
        task: TaskStart {
            tool_call_id: "x".to_string(),
            again: Some(task.task_id.clone()),
            ..TaskStart::default()
        },
    };
    let why = super::super::workers::start(&run_id, &ask, super::super::RunLimits::default()).unwrap_err();
    assert!(why.contains("it waits for its user"), "{why}");
    assert!(run_of(&bed, &task.child_run_id).waits_for_user());
    // a turn of its user's own in its conversation is not the manager's to steer either
    let run = ("agentRunId", task.child_run_id.as_str());
    let parent = |value: Value| {
        let found = bed
            .facade
            .find(RUN)
            .unwrap()
            .eq(run.0, Value::string(run.1))
            .disable_authz();
        found.update_all([("parentRunId".to_string(), value)]).unwrap();
    };
    parent(Value::Null);
    set(&bed, RUN, run, "statusId", RunState::Working.status_id());
    let why = super::super::workers::start(&run_id, &ask, super::super::RunLimits::default()).unwrap_err();
    assert!(why.contains("its user is writing with it"), "{why}");
    set(&bed, RUN, run, "statusId", RunState::InputRequired.status_id());
    parent(Value::string(&run_id));
    fake::script("asks-a", vec![fake::Reply::text("Done")]);
    super::super::submit_input(&bed.factory, &task.child_run_id, USER, "answer", "Blue", None).unwrap();
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert!(last_sent("asks-a").contains("Blue it is"));
}

/// The most workers at once is the conf's, and a user's workers leave them their own chats.
#[test]
fn the_workers_of_a_run_have_a_limit_of_their_own() {
    let bed = bed("limit", BINDS);
    let _entered = bed.ctx.enter();
    let four = [give("explore"), give("explore"), give("explore"), give("review")];
    fake::script(
        "limit-a",
        vec![calls(&four), fake::Reply::text("Wait."), fake::Reply::text("Hello.")],
    );
    let gates = ["limit-1", "limit-2", "limit-3"];
    fake::script("limit-b", gates.iter().map(|gate| behind(gate, "Found")).collect());
    let run_id = start(&bed);
    until(|| waits(&bed, &run_id) && asked("limit-b") == 3);
    assert_eq!(tasks_of(&bed, &run_id).len(), 3);
    assert!(last_sent("limit-a").contains("3 tasks are at work, the most at once"));
    // four runs of the user's may wait or work at once: three workers and this one, and the three count for nothing
    for _ in 0..2 {
        let chat = start(&bed);
        assert_ne!(run_of(&bed, &chat).state, RunState::Rejected);
    }
    let counted = |bed: &Bed| {
        rows(bed, RUN, "userId", USER)
            .iter()
            .filter(|row| text_of(row, "parentRunId").is_none())
            .count()
    };
    assert_eq!(counted(&bed), 3);
    fake::script("limit-a", vec![fake::Reply::text("Done"); 4]);
    for gate in gates {
        fake::open_gate(gate);
    }
    until(|| run_of(&bed, &run_id).state.is_terminal());
}

const AGENT: &str = "moqui.agent.AgentDefinition";

/// The share set aside for the open tasks of a run, and the caps of its workers' runs.
fn shares(bed: &Bed, run_id: &str) -> (u64, Vec<Option<u64>>) {
    let caps = tasks_of(bed, run_id)
        .iter()
        .map(|task| run_of(bed, &task.child_run_id).limits.max_tokens)
        .collect();
    (aside(&bed.facade, run_id).unwrap().0, caps)
}

/// Each worker has an equal share of what is left, the manager one too, and what a worker did not use comes back.
#[test]
fn a_worker_has_a_share_of_what_is_left_and_gives_back_the_rest() {
    let bed = bed("share", BINDS);
    let _entered = bed.ctx.enter();
    set(&bed, AGENT, ("agentId", "assist"), "maxTokens", "90000");
    set(&bed, AGENT, ("agentId", "assist"), "maxCost", "1.5");
    fake::script(
        "share-a",
        vec![
            calls(&[give("explore"), give("review"), give("explore")]),
            fake::Reply::text("Wait."),
            fake::Reply::text("Done"),
        ],
    );
    fake::script("share-b", vec![behind("share-1", "Found"), behind("share-2", "Found")]);
    fake::script("share-c", vec![behind("share-3", "Reviewed")]);
    let run_id = start(&bed);
    until(|| waits(&bed, &run_id) && asked("share-b") + asked("share-c") == 3);
    let first = rows(&bed, "moqui.agent.AgentRunStep", "agentRunId", &run_id)
        .iter()
        .find(|step| int_of(step, "stepSeq") == Some(1))
        .map(|step| int_of(step, "inputTokens").unwrap() + int_of(step, "outputTokens").unwrap())
        .unwrap();
    let left = 90_000 - u64::try_from(first).unwrap();
    let (set_aside, caps) = shares(&bed, &run_id);
    assert!(
        caps.iter().flatten().all(|cap| cap.abs_diff(left / 4) <= 1),
        "three workers and their manager, alike: {caps:?} of {left}"
    );
    assert_eq!(set_aside, caps.iter().flatten().sum::<u64>());
    let cost = run_of(&bed, &tasks_of(&bed, &run_id)[0].child_run_id)
        .limits
        .max_cost
        .unwrap();
    assert!(cost > Decimal::new(36, 2) && cost <= Decimal::new(375, 3), "{cost}");
    fake::open_gate("share-1");
    until(|| tasks_of(&bed, &run_id).iter().filter(|task| task.settled()).count() == 1);
    assert!(shares(&bed, &run_id).0.abs_diff(left / 4 * 2) <= 2);
    fake::open_gate("share-2");
    fake::open_gate("share-3");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert_eq!(aside(&bed.facade, &run_id).unwrap(), (0, Decimal::ZERO));
    totals_add_up(&bed, &run_id);
}

/// However long the workers go on, all together stay within the manager's caps: a worker ends when its share does, and
/// its manager reads that and goes on with what came back.
#[test]
fn all_together_never_spend_more_than_the_manager_may() {
    let bed = bed("most", BINDS);
    let _entered = bed.ctx.enter();
    set(&bed, AGENT, ("agentId", "assist"), "maxTokens", "60000");
    let looks = || calls(&[("dates", json!({}))]);
    fake::script(
        "most-a",
        vec![
            calls(&[give("explore"), give("review"), give("explore")]),
            calls(&[("task_wait", json!({}))]),
            fake::Reply::text("Done"),
        ],
    );
    fake::script("most-b", vec![looks(); 40]);
    fake::script("most-c", vec![looks(); 40]);
    let run_id = start(&bed);
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    let tasks = tasks_of(&bed, &run_id);
    assert!(tasks.iter().all(|task| task.cause.as_deref() == Some("failed")));
    assert!(
        tasks[0].result.contains("used its share of the tokens"),
        "{}",
        tasks[0].result
    );
    for task in &tasks {
        let child = run_of(&bed, &task.child_run_id);
        let (spent, most) = (
            child.input_tokens + child.output_tokens,
            child.limits.max_tokens.unwrap(),
        );
        assert!(spent > 0 && spent <= most, "{spent} of {most}");
    }
    let run = run_of(&bed, &run_id);
    assert!(run.input_tokens + run.output_tokens <= 60_000, "{run:?}");
    totals_add_up(&bed, &run_id);
}

/// Starts at the same moment: no more than the limit, and no token set aside twice.
#[test]
fn starts_at_the_same_moment_share_one_budget() {
    let bed = bed("starts", BINDS);
    let _entered = bed.ctx.enter();
    set(&bed, AGENT, ("agentId", "assist"), "maxTokens", "100000");
    for round in 0..10 {
        fake::clear("starts-a");
        fake::clear("starts-b");
        let gate = format!("starts-{round}");
        fake::script("starts-a", vec![behind(&gate, "Done")]);
        fake::script("starts-b", vec![fake::Reply::text("Found"); 3]);
        let run_id = start(&bed);
        until(|| asked("starts-a") == 1);
        let together = Arc::new(Barrier::new(6));
        let threads: Vec<_> = (0..6)
            .map(|at| {
                let (factory, run_id, together) = (Arc::clone(&bed.factory), run_id.clone(), Arc::clone(&together));
                std::thread::spawn(move || {
                    let context = factory.new_context();
                    let _entered = context.enter();
                    let ask = super::super::workers::Ask {
                        worker_id: "explore",
                        text: "Look",
                        conversation_id: None,
                        task: TaskStart {
                            tool_call_id: format!("{run_id}-{at}"),
                            title: "Look".to_string(),
                            ..TaskStart::default()
                        },
                    };
                    together.wait();
                    super::super::workers::start(&run_id, &ask, RunLimits::default()).is_ok()
                })
            })
            .collect();
        let started = threads.into_iter().map(|thread| thread.join().unwrap());
        let started = started.filter(|started| *started).count();
        let (_, caps) = shares(&bed, &run_id);
        // one that ended already left its place, and what it did not use, to another
        assert!(started >= 3 && caps.len() == started, "round {round}: {started}");
        cancel_run(&bed.factory, &run_id, None).unwrap();
        fake::open_gate(&gate);
        until(|| {
            run_of(&bed, &run_id).state.is_terminal()
                && tasks_of(&bed, &run_id)
                    .iter()
                    .all(|task| run_of(&bed, &task.child_run_id).state.is_terminal())
        });
        totals_add_up(&bed, &run_id);
        assert_eq!(aside(&bed.facade, &run_id).unwrap().0, 0);
    }
}

/// A share too small for a worker to do anything with is refused, of the tokens and of the cost.
#[test]
fn a_worker_is_not_started_with_too_little() {
    let bed = bed("little", BINDS);
    let _entered = bed.ctx.enter();
    for (cap, value, what) in [("maxTokens", "12000", "tokens"), ("maxCost", "0.02", "cost")] {
        fake::clear("little-a");
        set(&bed, AGENT, ("agentId", "assist"), cap, value);
        fake::script("little-a", vec![calls(&[give("review")]), fake::Reply::text("Done")]);
        let run_id = start(&bed);
        assert_eq!(ended(&bed, &run_id), RunState::Completed);
        let sent = last_sent("little-a");
        assert!(
            sent.contains(&format!("may still spend ({what}) is too little")),
            "{what}: {sent}"
        );
        assert!(tasks_of(&bed, &run_id).is_empty() && asked("little-c") == 0);
        set(&bed, AGENT, ("agentId", "assist"), cap, "1000000");
    }
}

/// What a step's calls beside its own spent is off what is left, for the judge of an act too.
#[test]
fn what_is_left_is_less_what_the_side_calls_spent() {
    let budget = super::super::Budget {
        bounded: true,
        caps: RunLimits {
            max_tokens: Some(1000),
            max_cost: Some(Decimal::ONE),
            ..RunLimits::default()
        },
        tokens: 100,
        aside_tokens: 200,
        side_tokens: 300,
        side_cost: Decimal::new(25, 2),
        ..super::super::Budget::default()
    };
    let room = budget.room().unwrap();
    assert_eq!((room.tokens, room.cost), (Some(400), Some(Decimal::new(75, 2))));
}

/// A manager that may only read has the workers that only read, and they are a read of it; one that may write by now gets
/// nothing to do.
#[test]
fn a_manager_that_only_reads_has_the_workers_that_do() {
    let bed = bed("reader", BINDS);
    let _entered = bed.ctx.enter();
    for agent in ["assist", "explore"] {
        let rule = [
            ("agentToolPolicyId", agent),
            ("agentId", agent),
            ("sequenceNum", "1"),
            ("toolPattern", "*"),
            ("classificationEnumId", "AgclRead"),
        ];
        row(&bed.facade, "moqui.agent.AgentToolPolicy", &rule);
    }
    fake::script(
        "reader-a",
        vec![
            calls(&[give("explore"), give("review")]),
            fake::Reply::text("Wait."),
            fake::Reply::text("Done"),
        ],
    );
    fake::script("reader-b", vec![behind("reader-1", "Found it")]);
    let run_id = start(&bed);
    until(|| asked("reader-b") == 1 && waits(&bed, &run_id));
    let sent = last_sent("reader-a");
    assert!(sent.contains("review may change something"), "{sent}");
    let agent = super::super::AgentDef::load(&bed.facade, "assist").unwrap().unwrap();
    let policy = crate::tools::ToolPolicy::load(&bed.facade, "assist").unwrap();
    let tools = crate::tools::tasks::of_agent(&bed.facade, &agent, &policy, false);
    assert!(tools.iter().all(|tool| tool.spec().classification.is_read()));
    let gives = &tools[0].spec().description;
    assert!(gives.contains("- explore") && !gives.contains("- review"), "{gives}");
    assert_eq!(tasks_of(&bed, &run_id).len(), 1);
    fake::open_gate("reader-1");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert!(last_sent("reader-a").contains("Found it"));
}

/// In Plan a worker that only reads is given a task, and one that may write is not.
#[test]
fn plan_gives_tasks_to_readers_alone() {
    let bed = bed("plans", BINDS);
    let _entered = bed.ctx.enter();
    set(
        &bed,
        "moqui.agent.AgentDefinition",
        ("agentId", "assist"),
        "modes",
        "plan",
    );
    let rule = |agent: &str, sequence: &str, pattern: &str, class: &str| {
        row(
            &bed.facade,
            "moqui.agent.AgentToolPolicy",
            &[
                ("agentToolPolicyId", &format!("{agent}-{sequence}")),
                ("agentId", agent),
                ("sequenceNum", sequence),
                ("toolPattern", pattern),
                ("classificationEnumId", class),
            ],
        );
    };
    rule("explore", "1", "data", "AgclRead");
    rule("explore", "9", "*", "AgclRead");
    // the last rule of this one lets a write through
    rule("review", "1", "*", "AgclWrite");
    fake::script(
        "plans-a",
        vec![
            calls(&[give("explore"), give("review")]),
            calls(&[("task_wait", json!({}))]),
            fake::Reply::steps(vec![
                Step::Gate("plans-1".to_string()),
                Step::Tool {
                    id: "look".to_string(),
                    name: "task_status".to_string(),
                    arguments: "{}".to_string(),
                    pieces: 1,
                },
                Step::Finish("tool_calls".to_string()),
            ]),
        ],
    );
    fake::script("plans-b", vec![fake::Reply::text("Found it")]);
    let request = super::super::StartRequest {
        user_id: USER.to_string(),
        text: "Plan it".to_string(),
        mode: Some(crate::approval::mode::Mode::Plan),
        ..super::super::StartRequest::default()
    };
    let run_id = super::super::start_run(&bed.factory, &request).unwrap().run_id;
    until(|| asked("plans-a") == 3);
    let tasks = tasks_of(&bed, &run_id);
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].agent_id, "explore");
    let refusals = || last_sent("plans-a").matches("plan_mode").count();
    let once = refusals();
    assert!(once > 0);
    assert_eq!(asked("plans-c"), 0);
    // nor is more given to one that may write by now
    let last = ("agentToolPolicyId", "explore-9");
    set(
        &bed,
        "moqui.agent.AgentToolPolicy",
        last,
        "classificationEnumId",
        "AgclWrite",
    );
    let more = json!({"task": tasks[0].task_id, "message": "And then?"});
    fake::script(
        "plans-a",
        vec![calls(&[("task_send", more)]), fake::Reply::text("The plan.")],
    );
    fake::open_gate("plans-1");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert!(refusals() > once);
    assert_eq!((asked("plans-b"), tasks_of(&bed, &run_id)[0].turn), (1, 1));
}

/// A worker whose model is down fails, and its manager is told so and goes on.
#[test]
fn a_worker_that_fails_is_news_too() {
    let bed = bed("fails", BINDS);
    let _entered = bed.ctx.enter();
    fake::script(
        "fails-a",
        vec![
            calls(&[give("explore")]),
            calls(&[("task_wait", json!({}))]),
            fake::Reply::text("Done"),
        ],
    );
    fake::script("fails-b", down());
    fake::script("fails-near", down());
    let run_id = start(&bed);
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    let sent = last_sent("fails-a");
    assert!(
        sent.contains("The worker failed") && sent.contains("It failed:"),
        "{sent}"
    );
    assert_eq!(tasks_of(&bed, &run_id)[0].cause.as_deref(), Some("failed"));
}

/// A worker that ends without an answer, at its step cap, at its share of the budget or on a model that takes no call,
/// wakes the manager that waits for it, which goes on with what it left; nobody is asked to let the worker go on. One at
/// its turns has a last step with no tool, and what it says there is its manager's; when it says nothing there, its manager
/// is told that `task_send` lets it go on.
#[test]
fn a_worker_that_ends_without_an_answer_wakes_its_waiting_manager() {
    let looks = || calls(&[("dates", json!({}))]);
    let summed = fake::Reply::text("Found A in a.rs:3 so far; b.rs is left");
    for (name, worker, left) in [
        (
            "capped",
            vec![looks(); 40],
            "limit of 2 turns, and said nothing of what it found: task_send gives it more",
        ),
        (
            "summed",
            vec![looks(), looks(), summed],
            "limit of 2 turns\n\nFound A in a.rs:3 so far; b.rs is left",
        ),
        ("spent", vec![looks(); 40], "the worker used its share of the tokens"),
        ("broken", down(), "It failed:"),
    ] {
        let bed = bed(name, BINDS);
        let _entered = bed.ctx.enter();
        fake::script(
            &format!("{name}-a"),
            vec![
                calls(&[give("explore")]),
                calls(&[("task_wait", json!({}))]),
                fake::Reply::text("Done"),
            ],
        );
        match name {
            "capped" | "summed" => set(&bed, AGENT, ("agentId", "explore"), "maxSteps", "2"),
            "spent" => set(&bed, AGENT, ("agentId", "assist"), "maxTokens", "30000"),
            _ => fake::script(&format!("{name}-near"), down()),
        }
        fake::script(&format!("{name}-b"), worker);
        let run_id = start(&bed);
        assert_eq!(ended(&bed, &run_id), RunState::Completed, "{name}");
        let sent = last_sent(&format!("{name}-a"));
        assert!(
            sent.contains("The worker failed") && sent.contains(&left.replace('\n', "\\n")),
            "{name}: {sent}"
        );
        let task = &tasks_of(&bed, &run_id)[0];
        assert_eq!(task.cause.as_deref(), Some("failed"), "{name}");
        let worker = run_of(&bed, &task.child_run_id);
        assert_eq!((worker.state, worker.pause_kind), (RunState::Failed, None), "{name}");
        assert!(
            rows(&bed, "moqui.agent.AgentQuestion", "agentRunId", &task.child_run_id).is_empty(),
            "{name}: nobody is asked"
        );
        if name == "capped" || name == "summed" {
            let requests = fake::requests(&format!("{name}-b"));
            let last = requests.last().unwrap();
            assert_eq!(requests.len(), 3, "two turns and a last step: {name}");
            // the last step's calls are not stored: a later message to the worker would find them open
            let calls = rows(&bed, super::super::TOOL_CALL, "agentRunId", &task.child_run_id);
            assert_eq!(calls.len(), 2, "{name}: a call a turn, none of the last step");
            assert!(
                last["tools"].as_array().unwrap().is_empty()
                    && last.to_string().contains("You have reached your limit of turns"),
                "{name}: {last}"
            );
        }
    }
}

/// Two workers end at the same moment, as their manager answers: both are read, once, and nothing is lost or left waiting.
#[test]
fn ends_at_the_same_moment_are_each_read_once() {
    let bed = bed("race", BINDS);
    let _entered = bed.ctx.enter();
    for round in 0..ROUNDS {
        let gate = |name: &str| format!("race-{name}-{round}");
        fake::clear("race-a");
        fake::script(
            "race-a",
            vec![calls(&[give("explore"), give("review")]), behind(&gate("a"), "So far.")],
        );
        fake::script("race-a", vec![fake::Reply::text("Read."); 4]);
        fake::script("race-b", vec![behind(&gate("b"), "Found B")]);
        fake::script("race-c", vec![behind(&gate("c"), "Found C")]);
        let run_id = start(&bed);
        until(|| asked("race-a") == 2 && tasks_of(&bed, &run_id).len() == 2);
        let together = Arc::new(Barrier::new(3));
        let threads: Vec<_> = ["a", "b", "c"]
            .iter()
            .map(|name| {
                let (gate, together) = (gate(name), Arc::clone(&together));
                std::thread::spawn(move || {
                    together.wait();
                    fake::open_gate(&gate);
                })
            })
            .collect();
        threads.into_iter().for_each(|thread| thread.join().unwrap());
        assert_eq!(ended(&bed, &run_id), RunState::Completed, "round {round}");
        let sent = last_sent("race-a");
        for found in ["Found B", "Found C"] {
            assert_eq!(sent.matches(found).count(), 1, "round {round}: {found} in {sent}");
        }
        let tasks = tasks_of(&bed, &run_id);
        assert!(tasks.iter().all(|task| task.delivery == Some(Delivery::Delivered)));
        totals_add_up(&bed, &run_id);
    }
}

/// A cancel as the worker ends: one of them is first, and the task, the news and the spend go by that one.
#[test]
fn a_cancel_as_a_worker_ends_leaves_one_end() {
    let bed = bed("first", BINDS);
    let _entered = bed.ctx.enter();
    let mut seen = std::collections::BTreeSet::new();
    for round in 0..ROUNDS {
        let gate = format!("first-{round}");
        fake::clear("first-a");
        fake::script(
            "first-a",
            vec![calls(&[give("explore")]), calls(&[("task_wait", json!({}))])],
        );
        fake::script("first-a", vec![fake::Reply::text("Read."); 4]);
        fake::script("first-b", vec![behind(&gate, "Found it")]);
        let run_id = start(&bed);
        until(|| waits(&bed, &run_id) && asked("first-b") == (round + 1).min(64));
        let task = tasks_of(&bed, &run_id)[0].clone();
        let together = Arc::new(Barrier::new(2));
        let opener = {
            let together = Arc::clone(&together);
            std::thread::spawn(move || {
                together.wait();
                fake::open_gate(&gate);
            })
        };
        together.wait();
        if round % 2 == 1 {
            std::thread::sleep(std::time::Duration::from_micros(500 * u64::try_from(round).unwrap()));
        }
        let (_, did) = cancel(&bed.facade, &run_id, &task.task_id).unwrap().unwrap();
        if did {
            cancel_run(&bed.factory, &task.child_run_id, None).unwrap();
        }
        super::super::waits::tasks_moved(&bed.factory, &bed.facade, &run_id);
        opener.join().unwrap();
        assert_eq!(ended(&bed, &run_id), RunState::Completed, "round {round}");
        until(|| tasks_of(&bed, &run_id)[0].settled());
        let task = tasks_of(&bed, &run_id)[0].clone();
        assert_eq!(task.cause.as_deref(), Some(if did { "canceled" } else { "answered" }));
        assert_eq!(last_sent("first-a").contains("Found it"), !did, "round {round}");
        totals_add_up(&bed, &run_id);
        seen.insert(did);
    }
    assert!(!seen.is_empty());
}

/// The server stopped after an end was committed and before anyone was told: the news is there, and the watcher wakes the
/// manager; and a worker whose manager ended is stopped by the recovery sweep.
#[test]
fn what_a_stop_left_undone_is_done_after_it() {
    let bed = bed("left", BINDS);
    let _entered = bed.ctx.enter();
    fake::script(
        "left-a",
        vec![
            calls(&[give("explore")]),
            fake::Reply::text("Wait."),
            fake::Reply::text("Done"),
        ],
    );
    fake::script(
        "left-b",
        vec![calls(&[("ask", json!({"question": "Which?", "options": ["A", "B"]}))])],
    );
    let run_id = start(&bed);
    until(|| {
        waits(&bed, &run_id) && {
            let tasks = tasks_of(&bed, &run_id);
            !tasks.is_empty() && run_of(&bed, &tasks[0].child_run_id).waits_for_user()
        }
    });
    let child = tasks_of(&bed, &run_id)[0].child_run_id.clone();
    // the watcher may be just arming it, or have it in hand
    let mut gone = 0;
    while gone < 10 {
        let there = super::super::engine(&bed.factory).waits().has(&run_id);
        gone = if there { 0 } else { gone + 1 };
        super::super::waits::forget_all(&bed.factory);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    super::super::in_tx(&bed.facade, || {
        let mut row = rows(&bed, RUN, "agentRunId", &child).remove(0);
        row.set("statusId", Value::string(RunState::Completed.status_id()));
        super::ended(Some(&bed.factory), &bed.facade, &row)
    })
    .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(waits(&bed, &run_id), "nobody looks");
    super::super::lease::sweep_logged(&bed.factory);
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert!(
        last_sent("left-a").contains("state=\\\"completed\\\""),
        "{}",
        last_sent("left-a")
    );
    // the worker's own run never ended here, and the manager's end stopped it; as if the server had stopped first
    until(|| run_of(&bed, &child).state.is_terminal());
    for (field, value) in [
        ("statusId", RunState::InputRequired.status_id()),
        ("cancelRequested", "N"),
    ] {
        set(&bed, RUN, ("agentRunId", &child), field, value);
    }
    super::super::lease::sweep_logged(&bed.factory);
    assert_eq!(run_of(&bed, &child).state, RunState::Canceled);
}

/// The server stopped between the commit of a canceled task and the stop of its worker: the sweep stops it, and so does the
/// manager's call made again.
#[test]
fn a_worker_left_at_work_by_a_canceled_task_is_stopped() {
    let bed = bed("half", BINDS);
    let _entered = bed.ctx.enter();
    let status = Step::Tool {
        id: "look".to_string(),
        name: "task_status".to_string(),
        arguments: "{}".to_string(),
        pieces: 1,
    };
    let looks = vec![
        Step::Gate("half-m".to_string()),
        status,
        Step::Finish("tool_calls".to_string()),
    ];
    fake::script(
        "half-a",
        vec![calls(&[give("explore"), give("review")]), fake::Reply::steps(looks)],
    );
    fake::script("half-b", vec![behind("half-1", "Found A")]);
    fake::script("half-c", vec![behind("half-2", "Found B")]);
    let run_id = start(&bed);
    until(|| asked("half-a") == 2 && asked("half-b") == 1 && asked("half-c") == 1);
    let tasks = tasks_of(&bed, &run_id);
    for task in &tasks {
        assert!(cancel(&bed.facade, &run_id, &task.task_id).unwrap().unwrap().1);
    }
    let at_work = |task: &Task| {
        let run = run_of(&bed, &task.child_run_id);
        !run.state.is_terminal() && !run.cancel_requested
    };
    assert!(tasks.iter().all(at_work));
    fake::script(
        "half-a",
        vec![
            calls(&[("task_cancel", json!({"task": tasks[0].task_id}))]),
            // Completing the manager also stops both workers. Keep that third cancellation
            // path out of the race until we have observed the retry and the sweep separately.
            behind("half-done", "Done"),
        ],
    );
    fake::open_gate("half-m");
    until(|| !at_work(&tasks[0]));
    assert!(at_work(&tasks[1]));
    super::super::lease::sweep_logged(&bed.factory);
    assert!(!at_work(&tasks[1]));
    fake::open_gate("half-done");
    fake::open_gate("half-1");
    fake::open_gate("half-2");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    until(|| tasks_of(&bed, &run_id).iter().all(Task::settled));
    for task in tasks {
        assert_eq!(run_of(&bed, &task.child_run_id).state, RunState::Canceled);
    }
}

#[test]
fn a_run_that_works_for_a_manager_is_settled_once_the_manager_is_gone() {
    let bed = bed("gone", BINDS);
    let _entered = bed.ctx.enter();
    fake::script("gone-a", vec![calls(&[give("explore")]), fake::Reply::text("Wait.")]);
    fake::script("gone-b", vec![behind("gone-1", "Found it")]);
    let run_id = start(&bed);
    until(|| waits(&bed, &run_id) && asked("gone-b") == 1);
    let child = tasks_of(&bed, &run_id)[0].child_run_id.clone();
    // the server stopped after the manager's end was committed and before its workers were canceled
    set(
        &bed,
        RUN,
        ("agentRunId", &run_id),
        "statusId",
        RunState::Failed.status_id(),
    );
    fake::open_gate("gone-1");
    assert_eq!(wait_for(&bed.factory, &child, WAIT).unwrap(), RunState::Completed);
    let task = &tasks_of(&bed, &run_id)[0];
    assert_eq!(task.delivery, Some(Delivery::Disposed), "no one is left to read it");
}

/// The run of a worker that writes waits for its tree, made after the task's start: the recovery sweep leaves it alone, though
/// its lease lapsed (a crash between the two), so no step of it runs before the tree is there; one that is not held it takes.
#[test]
fn a_worker_held_for_its_tree_is_left_to_the_call_that_makes_it() {
    let bed = bed("treeheld", BINDS);
    let _entered = bed.ctx.enter();
    fake::script("treeheld-a", vec![behind("treeheld-m", "Done")]);
    let run_id = start(&bed);
    until(|| asked("treeheld-a") == 1);
    let ask = super::super::workers::Ask {
        worker_id: "explore",
        text: "Write it",
        conversation_id: None,
        task: TaskStart {
            tool_call_id: "held-call".to_string(),
            title: "Held".to_string(),
            held: true,
            ..TaskStart::default()
        },
    };
    let started = super::super::workers::start(&run_id, &ask, super::super::RunLimits::default()).unwrap();
    let task = of_call(&bed.facade, "held-call").unwrap().unwrap();
    assert!(task.held && task.child_run_id == started.run_id);
    let lapse = || {
        let past = moqui_core::user::stamp_value(super::super::now_millis() - 1_000);
        let run = bed
            .facade
            .find(RUN)
            .unwrap()
            .eq("agentRunId", Value::string(&started.run_id));
        run.disable_authz()
            .update_all([("leaseExpireDate".to_string(), past)])
            .unwrap();
    };
    lapse();
    let attempt = run_of(&bed, &started.run_id).attempt;
    assert_eq!(super::super::lease::sweep(&bed.factory).unwrap(), 0);
    assert_eq!(run_of(&bed, &started.run_id).attempt, attempt);
    // the manager's call made again, by its id, makes what was not and hands the run on
    fake::script("treeheld-b", vec![fake::Reply::text("Written")]);
    let said = match delegate_again(&bed, &run_id, "held-call", &[]) {
        ToolOutcome::Done(result) => result.text,
        other => panic!("{other:?}"),
    };
    assert!(
        said.contains(&format!("Task {} is with explore", task.task_id)),
        "{said}"
    );
    assert!(!of_call(&bed.facade, "held-call").unwrap().unwrap().held);
    until(|| asked("treeheld-b") == 1);
    assert_eq!(tasks_of(&bed, &run_id).len(), 1);
    cancel_run(&bed.factory, &run_id, None).unwrap();
    fake::open_gate("treeheld-m");
    until(|| run_of(&bed, &run_id).state.is_terminal() && run_of(&bed, &started.run_id).state.is_terminal());
}

/// Two names of one path meet, and so does a path inside another; a name that only begins as another does not.
#[test]
fn paths_meet_by_their_names_and_inside_one_another() {
    assert_eq!(path_key("component://site/entity/"), "site/entity");
    assert_eq!(path_key(" site:entity/A.xml "), "site/entity/A.xml");
    assert_eq!(path_key("./a\\b"), "a/b");
    assert_eq!(path_key("/abs/path"), "/abs/path");
    assert!(meets(
        &path_key("component://site/entity"),
        &path_key("site:entity/A.xml")
    ));
    assert!(meets("site/entity", "site/entity"));
    assert!(!meets("site/ent", "site/entity"));
    assert!(!meets("site/entity", "other/entity"));
    assert!(!meets("", "site"));
}

/// A task that is not given after what was made for it keeps it, and the failure says what it is.
#[test]
fn a_failure_after_something_was_made_tells_of_it() {
    use crate::tools::tasks::with_notes;
    let failed = crate::tools::format::ToolError::new("worker", "It could not start.").outcome();
    let ToolOutcome::Failed(text) = with_notes(failed.clone(), "You work in a worktree of site") else {
        panic!("not a failure");
    };
    let error: Json = serde_json::from_str(&text).unwrap();
    assert_eq!(error["error"], "worker");
    assert_eq!(
        error["instruction"],
        "It could not start. The task was not given; what was made for it stays: You work in a worktree of site."
    );
    assert_eq!(with_notes(failed.clone(), ""), failed);
}

/// The `delegate_task` call `call_id` of the manager run `run_id` made again, as after a crash, giving `explore` a task.
fn delegate_again(bed: &Bed, run_id: &str, call_id: &str, paths: &[&str]) -> ToolOutcome {
    let manager = run_of(bed, run_id);
    let agent = crate::run::AgentDef::load(&bed.facade, "assist").unwrap().unwrap();
    let user = crate::run::context::UserRef {
        user_id: USER.to_string(),
        username: USER.to_string(),
    };
    let run_ref = crate::run::context::RunRef {
        run_id: run_id.to_string(),
        conversation_id: manager.conversation_id.clone(),
        step_seq: 1,
    };
    let mut budget = crate::run::Budget::default();
    let mut sink = crate::run::EventSink::new(&bed.factory, &bed.facade, run_id, USER);
    let cancel = crate::provider::CancelToken::default();
    let call = crate::run::context::ToolCallRef {
        tool_call_id: call_id.to_string(),
        provider_call_id: call_id.to_string(),
        name: "delegate_task".to_string(),
        classification: crate::tools::Classification::Write,
    };
    let mut ctx = crate::run::TurnContext {
        run: Some(&run_ref),
        user: &user,
        agent: &agent,
        surface: manager.surface,
        caps: &manager.caps,
        budget: &mut budget,
        cancel: &cancel,
        events: &mut sink,
        screen: None,
        approvals: crate::run::context::Approvals::new(crate::tools::ApprovalMode::Ask, true),
        spill: crate::run::context::Spill {
            result_cap: 8000,
            list_limit: 0,
            run_id: None,
            tool_call_id: call_id,
        },
        call: &call,
    };
    let args = json!({"agent": "explore", "title": "Held", "task": "Write it", "paths": paths});
    crate::tools::AgentTool::call(&crate::tools::tasks::DelegateTask::default(), &mut ctx, args)
}

/// The path of a task whose tree cannot be made: a component that fails to make what its worker works in.
const UNMADE: &str = "unmade:x";

struct Unmade;

impl crate::tools::tasks::TaskAdds for Unmade {
    fn adds(
        &self,
        _ctx: &crate::run::TurnContext<'_>,
        _worker_id: &str,
    ) -> Result<Option<crate::tools::tasks::Added>, crate::tools::format::ToolError> {
        Ok(None)
    }

    fn begun(
        &self,
        _ctx: &crate::run::TurnContext<'_>,
        giving: &crate::tools::tasks::Giving<'_>,
        _task_id: &str,
        _worker: &str,
    ) -> Result<Option<crate::tools::tasks::Added>, crate::tools::format::ToolError> {
        if giving.paths.iter().any(|path| path == UNMADE) {
            return Err(crate::tools::format::ToolError::new("no_worktree", "Nothing was made."));
        }
        Ok(None)
    }
}

crate::submit_task_adds!(&Unmade);

/// A held task whose call made again cannot make its tree ends as the first call's would, so nothing holds it; and a held run
/// whose task was canceled before its run was told to stop is never resumed by the sweep.
#[test]
fn a_held_task_that_is_not_made_ends() {
    let bed = bed("unmade", BINDS);
    let _entered = bed.ctx.enter();
    fake::script("unmade-a", vec![behind("unmade-m", "Done")]);
    let run_id = start(&bed);
    until(|| asked("unmade-a") == 1);
    let held = |call: &str| {
        let ask = super::super::workers::Ask {
            worker_id: "explore",
            text: "Write it",
            conversation_id: None,
            task: TaskStart {
                tool_call_id: call.to_string(),
                title: "Held".to_string(),
                held: true,
                ..TaskStart::default()
            },
        };
        let started = super::super::workers::start(&run_id, &ask, super::super::RunLimits::default()).unwrap();
        (of_call(&bed.facade, call).unwrap().unwrap(), started.run_id)
    };
    let (_, child) = held("unmade-call");
    let ToolOutcome::Failed(why) = delegate_again(&bed, &run_id, "unmade-call", &[UNMADE]) else {
        panic!("it was given");
    };
    assert!(why.contains("no_worktree"), "{why}");
    assert_eq!(
        of_call(&bed.facade, "unmade-call").unwrap().unwrap().state,
        TaskState::Canceled
    );
    until(|| run_of(&bed, &child).state.is_terminal());
    assert_eq!(asked("unmade-b"), 0);

    // canceled, and its run not told yet (a server that stopped between the two)
    let (task, child) = held("canceled-call");
    let canceled = ("taskId", task.task_id.as_str());
    set(
        &bed,
        "moqui.agent.AgentDelegatedTask",
        canceled,
        "statusId",
        TaskState::Canceled.status_id(),
    );
    let past = moqui_core::user::stamp_value(super::super::now_millis() - 1_000);
    let run = bed.facade.find(RUN).unwrap().eq("agentRunId", Value::string(&child));
    run.disable_authz()
        .update_all([("leaseExpireDate".to_string(), past)])
        .unwrap();
    assert_eq!(super::super::lease::sweep(&bed.factory).unwrap(), 0);
    assert_eq!(asked("unmade-b"), 0);
    cancel_run(&bed.factory, &run_id, None).unwrap();
    fake::open_gate("unmade-m");
    until(|| run_of(&bed, &run_id).state.is_terminal());
}
