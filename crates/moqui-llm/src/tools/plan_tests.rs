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
//! `present_plan` against the scripted fake provider: a plan sent back and approved, what approving it changes and what
//! it does not, its steps, and who has the tool.

use serde_json::{json, Value as Json};

use super::{context_lines, of_conversation, open_of_conversation, Presented, NAME};
use crate::approval::mode::{self, Mode};
use crate::approval::plan_tests::{bed, choose, say, sent, tool_step, Bed, USER, WAIT};
use crate::approval::{self, Channel, DecideError, Decider, Decision, TargetKind};
use crate::provider::fake;
use crate::run::{self, RunState, StartRequest};
use crate::tools::tests::calls;

fn plan(title: &str) -> Json {
    json!({"title": title, "summary": "Two orders get a new date", "steps": ["Change order 1", "Change order 2"],
        "text": "# Dates\n\nOrders 1 and 2."})
}

fn waiting(bed: &Bed, run_id: &str) -> approval::ApprovalView {
    assert_eq!(
        run::wait_for(&bed.factory, run_id, WAIT).unwrap(),
        RunState::InputRequired
    );
    let run = run::load_run(&bed.facade, run_id).unwrap().unwrap();
    approval::load(&bed.facade, &run.pause_ref.unwrap()).unwrap().unwrap()
}

fn decide(bed: &Bed, approval_id: &str, decision: Decision) -> Result<approval::Decided, DecideError> {
    let user = Decider::scripted(USER, Channel::Drawer);
    approval::decide(&bed.factory, approval_id, &user, &decision)
}

fn mode_now(bed: &Bed, run_id: &str) -> Mode {
    let run = run::load_run(&bed.facade, run_id).unwrap().unwrap();
    mode::of_run(&bed.facade, &run).unwrap()
}

/// Sent back, the same run plans on with the feedback and presents the same plan again; approved, it goes on in Manual
/// with its steps, and a write still asks.
#[test]
fn an_approved_plan_ends_planning_and_approves_no_write() {
    let bed = bed("present");
    let _entered = bed.ctx.enter();
    let (run_id, conversation_id, _) = say(
        &bed,
        None,
        "Move the dates",
        Some(Mode::Plan),
        vec![
            tool_step("p1", NAME, plan("Dates")),
            tool_step("p2", NAME, plan("New dates")),
            tool_step("w1", "test_approve", json!({"key": "plan-step"})),
        ],
    );
    let card = waiting(&bed, &run_id);
    assert_eq!(card.target_kind, TargetKind::Plan);
    let shown = card.to_json();
    assert_eq!(shown["plan"]["steps"], json!(["Change order 1", "Change order 2"]));
    assert_eq!(shown["plan"]["text"], "# Dates\n\nOrders 1 and 2.");
    assert_eq!(
        (&shown["plan"]["next"], &shown["canPreview"]),
        (&json!(["manual"]), &Json::Null)
    );
    decide(
        &bed,
        &card.approval_id,
        Decision::Reject {
            pasted: Vec::new(),
            feedback: "Call it New dates".to_string(),
        },
    )
    .unwrap();
    let card = waiting(&bed, &run_id);
    let told = sent(&bed).last().unwrap().1.clone();
    assert!(
        told.contains("Plan is still on") && told.contains("Call it New dates"),
        "{told}"
    );
    assert_eq!(mode_now(&bed, &run_id), Mode::Plan);
    let kept = of_conversation(&bed.facade, &conversation_id);
    assert_eq!(
        (&kept["title"], &kept["version"], &kept["status"]),
        (&json!("New dates"), &json!(2), &json!("presented"))
    );

    // Auto-approve is not accepted yet, Plan is no way to go on, and neither decides the card
    for (mode, why) in [(Mode::Auto, "is off on this server"), (Mode::Plan, "not planned")] {
        let refused = decide(&bed, &card.approval_id, Decision::ApprovePlan { mode, arguments: None });
        assert!(
            matches!(&refused, Err(DecideError::Refused(text)) if text.contains(why)),
            "{refused:?}"
        );
    }
    decide(
        &bed,
        &card.approval_id,
        Decision::ApprovePlan {
            mode: Mode::Manual,
            arguments: None,
        },
    )
    .unwrap();
    let write = waiting(&bed, &run_id);
    assert_eq!(write.target_kind, TargetKind::Tool, "the first step's write asks");
    assert!(calls("plan-step").is_empty());
    assert_eq!(mode_now(&bed, &run_id), Mode::Manual);
    let messages = sent(&bed);
    let approved = &messages[messages.len() - 2].1;
    assert!(
        approved.contains("approved the plan") && approved.contains("1. Change order 1"),
        "{messages:?}"
    );
    assert!(
        messages.last().unwrap().1.starts_with("<mode name=\"manual\">"),
        "{messages:?}"
    );

    fake::script(
        &bed.endpoint,
        vec![
            tool_step("d1", NAME, json!({"action": "done", "step": 1})),
            tool_step("d2", NAME, json!({"action": "done", "step": 3})),
            tool_step("p3", NAME, plan("Again")),
            fake::Reply::text("One step is left."),
        ],
    );
    decide(&bed, &write.approval_id, Decision::Approve { arguments: None }).unwrap();
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    let kept = of_conversation(&bed.facade, &conversation_id);
    assert_eq!(
        (&kept["status"], &kept["steps"][0]["done"], &kept["steps"][1]["done"]),
        (&json!("approved"), &json!(true), &json!(false))
    );
    let results: Vec<String> = sent(&bed)
        .into_iter()
        .filter(|(role, _)| role == "tool")
        .map(|(_, text)| text)
        .collect();
    let last: Vec<&String> = results.iter().rev().take(3).collect();
    assert!(last[2].contains("Next is step 2"), "{last:?}");
    assert!(last[1].contains("no_step"), "{last:?}");
    assert!(
        last[0].contains("not_planning"),
        "a plan is presented only in Plan: {last:?}"
    );
}

/// A plan of something else is a plan of its own: the undecided one before it stays undecided and can be read and
/// presented by its title, until one that says so takes its place.
#[test]
fn a_second_plan_leaves_an_undecided_one() {
    let bed = bed("second-plan");
    let _entered = bed.ctx.enter();
    let mut conversation: Option<String> = None;
    let mut present = |arguments: Json| {
        let (run_id, id, _) = say(
            &bed,
            conversation.as_deref(),
            "Plan it",
            Some(Mode::Plan),
            vec![tool_step("p1", NAME, arguments)],
        );
        let card = waiting(&bed, &run_id);
        run::cancel_run(&bed.factory, &run_id, Some(USER)).unwrap();
        run::wait_for(&bed.factory, &run_id, WAIT).unwrap();
        conversation = Some(id.clone());
        (id, card)
    };
    let (conversation_id, _) = present(plan("Dates"));
    present(plan("Prices"));
    let lines = context_lines(&bed.facade, &conversation_id);
    assert!(
        lines.len() == 2 && lines[0].contains("\"Prices\"") && lines[1].contains("\"Dates\""),
        "{lines:?}"
    );
    let (_, card) = present(json!({"action": "again", "plan": "dates"}));
    assert_eq!(card.args["title"], "Dates");
    let mut other = plan("Other prices");
    other["replaces"] = json!("Prices");
    present(other);
    let lines = context_lines(&bed.facade, &conversation_id);
    assert!(
        lines.len() == 2 && lines[0].contains("\"Other prices\"") && lines[1].contains("\"Dates\""),
        "{lines:?}"
    );
}

/// Sent back with nothing said, the agent asks what to change, which ends the run: the plan of the answer is the same
/// plan, changed, and no second one is left undecided. Sent back with feedback and dropped, it stays.
#[test]
fn a_plan_asked_about_is_changed_in_the_next_run() {
    let bed = bed("asked-plan");
    let _entered = bed.ctx.enter();
    let (run_id, conversation_id, _) = say(
        &bed,
        None,
        "Move the dates",
        Some(Mode::Plan),
        vec![
            tool_step("p1", NAME, plan("Dates")),
            fake::Reply::text("What should change?"),
        ],
    );
    let card = waiting(&bed, &run_id);
    let feedback = String::new();
    decide(
        &bed,
        &card.approval_id,
        Decision::Reject {
            feedback,
            pasted: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    let (next, _, _) = say(
        &bed,
        Some(&conversation_id),
        "Order 1 alone",
        None,
        vec![
            tool_step("p2", NAME, plan("Date of order 1")),
            fake::Reply::text("As you say."),
        ],
    );
    let again = waiting(&bed, &next);
    assert_eq!(
        again.snapshot["plan"]["artifactId"],
        card.snapshot["plan"]["artifactId"]
    );
    assert_eq!(
        open_of_conversation(&bed.facade, &conversation_id)
            .as_array()
            .map(Vec::len),
        Some(1)
    );

    let feedback = "Not now".to_string();
    decide(
        &bed,
        &again.approval_id,
        Decision::Reject {
            feedback,
            pasted: Vec::new(),
        },
    )
    .unwrap();
    run::wait_for(&bed.factory, &next, WAIT).unwrap();
    let (last, _, _) = say(
        &bed,
        Some(&conversation_id),
        "Plan the prices",
        None,
        vec![tool_step("p3", NAME, plan("Prices"))],
    );
    waiting(&bed, &last);
    let open = open_of_conversation(&bed.facade, &conversation_id);
    assert_eq!(
        (open[0]["title"].as_str(), open[1]["title"].as_str()),
        (Some("Prices"), Some("Date of order 1")),
        "{open}"
    );
    assert_eq!(open[1]["text"], "# Dates\n\nOrders 1 and 2.");
}

/// An edit of the card that is no plan, or moves it to another file, is refused while the card still waits: Plan stays on.
/// Sent back once the user turned Plan off, the plan is not asked for again. Approved, it is read in every mode.
#[test]
fn a_plan_is_decided_as_it_reads() {
    let bed = bed("decided-plan");
    let _entered = bed.ctx.enter();
    let (run_id, conversation_id, _) = say(
        &bed,
        None,
        "Move the dates",
        Some(Mode::Plan),
        vec![
            tool_step("p1", NAME, plan("Dates")),
            tool_step("d1", NAME, json!({"action": "done", "step": 1})),
            tool_step("r1", NAME, json!({"action": "read"})),
            fake::Reply::text("Going on."),
        ],
    );
    let card = waiting(&bed, &run_id);
    let mut moved = card.args.clone();
    moved["file"] = json!("component://other/plan/X.md");
    for edited in [json!({"title": "x", "steps": []}), moved] {
        let refused = decide(
            &bed,
            &card.approval_id,
            Decision::Approve {
                arguments: Some(edited),
            },
        );
        assert!(
            matches!(&refused, Err(DecideError::Refused(why)) if why.contains("was not approved")),
            "{refused:?}"
        );
        assert_eq!(mode_now(&bed, &run_id), Mode::Plan);
    }
    decide(&bed, &card.approval_id, Decision::Approve { arguments: None }).unwrap();
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    let read = sent(&bed).last().unwrap().1.clone();
    assert!(
        read.contains("1. Change order 1 (done)\n2. Change order 2") && read.contains("Orders 1 and 2."),
        "{read}"
    );
    let lines = context_lines(&bed.facade, &conversation_id);
    assert!(
        lines[0].starts_with("plan approved: \"Dates\"") && lines[0].contains("1 of 2"),
        "{lines:?}"
    );

    let (next, _, _) = say(
        &bed,
        Some(&conversation_id),
        "Plan the prices",
        Some(Mode::Plan),
        vec![tool_step("p2", NAME, plan("Prices")), fake::Reply::text("As you say.")],
    );
    let card = waiting(&bed, &next);
    choose(&bed, &conversation_id, Mode::Manual);
    let feedback = "Just change order 1".to_string();
    decide(
        &bed,
        &card.approval_id,
        Decision::Reject {
            feedback,
            pasted: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(run::wait_for(&bed.factory, &next, WAIT).unwrap(), RunState::Completed);
    assert!(sent(&bed)
        .iter()
        .any(|(_, text)| text.contains("turned Plan off") && text.contains("order 1")));
}

/// The user's edits of the plan are what is approved, and the model reads them.
#[test]
fn an_edited_plan_is_the_one_approved() {
    let bed = bed("edited-plan");
    let _entered = bed.ctx.enter();
    let (run_id, conversation_id, _) = say(
        &bed,
        None,
        "Move the dates",
        Some(Mode::Plan),
        vec![tool_step("p1", NAME, plan("Dates")), fake::Reply::text("Going on.")],
    );
    let card = waiting(&bed, &run_id);
    let mut edited = card.args.clone();
    edited["steps"] = json!(["Change order 2"]);
    edited["text"] = json!("Order 2 alone.");
    decide(
        &bed,
        &card.approval_id,
        Decision::Approve {
            arguments: Some(edited),
        },
    )
    .unwrap();
    assert_eq!(run::wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Completed);
    assert!(sent(&bed)
        .iter()
        .any(|(_, text)| text.contains("which they edited") && text.contains("Order 2 alone.")));
    let kept = of_conversation(&bed.facade, &conversation_id);
    assert_eq!(kept["steps"], json!([{"text": "Change order 2", "done": false}]));
    assert_eq!(mode_now(&bed, &run_id), Mode::Manual);
}

/// The tool is in the list of an agent with Plan whatever the mode, so the list does not change with it, and never in
/// another agent's.
#[test]
fn only_an_agent_with_plan_has_the_tool_and_its_list_stays() {
    let bed = bed("offered");
    let _entered = bed.ctx.enter();
    let tools = || fake::requests(&bed.endpoint).last().unwrap()["tools"].clone();
    let has = |tools: &Json| tools.as_array().unwrap().iter().any(|tool| tool["name"] == NAME);
    let (_, conversation_id, _) = say(&bed, None, "Hello", None, vec![fake::Reply::text("Hi.")]);
    let manual = tools();
    assert!(has(&manual), "{manual}");
    choose(&bed, &conversation_id, Mode::Plan);
    say(
        &bed,
        Some(&conversation_id),
        "Plan it",
        None,
        vec![fake::Reply::text("Yes.")],
    );
    assert_eq!(tools(), manual);

    fake::script(&bed.endpoint, vec![fake::Reply::text("Hi.")]);
    let started = run::start_run(
        &bed.factory,
        &StartRequest {
            user_id: USER.to_string(),
            agent_id: "helper".to_string(),
            text: "Hello".to_string(),
            ..StartRequest::default()
        },
    )
    .unwrap();
    run::wait_for(&bed.factory, &started.run_id, WAIT).unwrap();
    assert!(!has(&tools()));
}

/// The wait for a plan is its own setting, 4 hours. When it runs out the run ends with a message and not a failure, the
/// plan is kept as expired and Plan stays on, the next message's context names it, and it is presented again as it is.
#[test]
fn a_plan_outlives_its_approval() {
    let bed = bed("expired-plan");
    let _entered = bed.ctx.enter();
    let (run_id, conversation_id, _) = say(
        &bed,
        None,
        "Move the dates",
        Some(Mode::Plan),
        vec![tool_step("p1", NAME, plan("Dates"))],
    );
    let card = waiting(&bed, &run_id);
    let wait = card.expires.unwrap() - card.created.unwrap();
    assert_eq!(wait, 240 * 60_000);
    let expire = |run_id: &str| {
        let past = run::stamp(run::now_millis() - 60_000);
        bed.facade
            .find(run::RUN)
            .unwrap()
            .eq("agentRunId", moqui_lib::object::Value::string(run_id))
            .update_all([("pauseExpireDate".to_string(), past)])
            .unwrap();
        assert_eq!(run::lease::expire_pauses(&bed.factory).unwrap(), 1);
    };
    expire(&run_id);
    let ended = run::load_run(&bed.facade, &run_id).unwrap().unwrap();
    assert_eq!(ended.state, RunState::Completed);
    let expired = approval::load(&bed.facade, &card.approval_id).unwrap().unwrap();
    assert_eq!(expired.status, approval::ApprovalStatus::Expired);
    assert_eq!(of_conversation(&bed.facade, &conversation_id)["status"], "expired");
    assert_eq!(mode_now(&bed, &run_id), Mode::Plan);
    let lines = context_lines(&bed.facade, &conversation_id);
    assert!(
        lines.len() == 1 && lines[0].starts_with("plan not decided: \"Dates\"") && lines[0].contains("again"),
        "{lines:?}"
    );

    // the next turn reads what was said, and presents the same plan with nothing written anew
    let (next, _, _) = say(
        &bed,
        Some(&conversation_id),
        "Go on with the plan",
        None,
        vec![
            tool_step("r1", NAME, json!({"action": "read"})),
            tool_step("a1", NAME, json!({"action": "again"})),
        ],
    );
    let again = waiting(&bed, &next);
    assert_eq!(again.args, card.args);
    let messages = sent(&bed);
    assert!(
        messages.iter().any(|(_, text)| text.contains("its time ran out")),
        "{messages:?}"
    );
    assert!(
        messages.last().unwrap().1.contains("Orders 1 and 2."),
        "read: {messages:?}"
    );

    // a message the user left while it waited is answered, not dropped
    fake::script(&bed.endpoint, vec![fake::Reply::text("It is kept.")]);
    run::submit_input(&bed.factory, &next, USER, "message", "Keep it for tomorrow", None).unwrap();
    expire(&next);
    assert_eq!(run::wait_for(&bed.factory, &next, WAIT).unwrap(), RunState::Completed);
    let messages = sent(&bed);
    assert!(
        messages
            .iter()
            .any(|(_, text)| text.starts_with("Keep it for tomorrow")),
        "{messages:?}"
    );
    assert_eq!(context_lines(&bed.facade, &conversation_id).len(), 1);
}

/// A plan given as text has in its file what the text leaves out, once, and is the same when it is written again.
#[test]
fn a_plans_document_is_whole() {
    let whole = Presented::of(&plan("Dates")).unwrap().document();
    assert_eq!(
        whole,
        "# Dates\n\nTwo orders get a new date\n\nOrders 1 and 2.\n\n## Steps\n\n1. Change order 1\n2. Change order 2\n"
    );
    let mut again = plan("Dates");
    again["text"] = json!(whole);
    assert_eq!(Presented::of(&again).unwrap().document(), whole);
}
