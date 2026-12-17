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

//! The reminder and the end of the time for a decision on a local worker's answer, on the bed of `wall_tests.rs`.

use std::sync::{Arc, Barrier};

use moqui_core::context::ExecutionContext;

use super::super::model::tests::{asked, bed, ended, row, start, until, Bed, USER};
use super::super::tasks::decide;
use super::super::tasks::tests::{behind, calls, give, last_sent, shown, tasks_of, waits};
use super::super::RunState;
use super::*;
use crate::approval::{Channel, DecideError, Decider};
use crate::provider::fake;

const SECRET: &str = "PAYROLL-6210";
const HOUR: i64 = 3_600_000;
const BINDS: &str =
    r#"<bind feature="assist" model="NAME-a"/><bind feature="explore" model="NAME-near" local-only="true"/>"#;

/// A manager that waits for the decision on its worker's answer: the run, and the task.
fn waiting_for_user(bed: &Bed, name: &str) -> (String, Task) {
    let (far, near) = (format!("{name}-a"), format!("{name}-near"));
    fake::clear(&far);
    fake::clear(&near);
    fake::script(&far, vec![calls(&[give("explore")]), fake::Reply::text("Asked.")]);
    fake::script(&far, vec![fake::Reply::text("Still."), fake::Reply::text("Done")]);
    let gate = format!("{name}-1");
    fake::script(&near, vec![behind(&gate, &format!("It is {SECRET}."))]);
    let run_id = start(bed);
    until(|| waits(bed, &run_id) && asked(&near) == 1);
    fake::open_gate(&gate);
    until(|| asked(&far) == 3 && waits(bed, &run_id));
    let task = tasks_of(bed, &run_id).remove(0);
    assert_eq!(task.delivery, Some(Delivery::WithUser));
    (run_id, task)
}

/// As if the user had been asked `hours` ago.
fn asked_ago(bed: &Bed, task: &Task, hours: i64) {
    let find = bed
        .facade
        .find(TASK)
        .unwrap()
        .eq("taskId", Value::string(&task.task_id));
    let asked = ("askedDate".to_string(), stamp(now_millis() - hours * HOUR));
    find.disable_authz().update_all([asked]).unwrap();
}

/// Sweep on two nodes at the same moment.
fn sweep_twice(bed: &Bed) {
    let factory = &bed.factory;
    let together = Arc::new(Barrier::new(2));
    std::thread::scope(|scope| {
        for _ in 0..2 {
            let together = Arc::clone(&together);
            scope.spawn(move || {
                let context = factory.new_context();
                let _entered = context.enter();
                together.wait();
                sweep(factory);
            });
        }
    });
}

fn topic(bed: &Bed) {
    let topic = [
        ("topic", "AgentInbox"),
        ("persistOnSend", "Y"),
        ("receiveNotifications", "Y"),
    ];
    row(&bed.facade, "moqui.security.user.NotificationTopic", &topic);
}

/// The reminders kept, each its title, its link and its message.
fn reminders(bed: &Bed) -> Vec<String> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let rows = bed
        .facade
        .find("moqui.security.user.NotificationMessage")
        .unwrap()
        .list()
        .unwrap();
    let of = |row: &moqui_core::entity::EntityValue| {
        ["titleText", "linkText", "messageJson"]
            .map(|field| text_of(row, field).unwrap_or_default())
            .join(" ")
    };
    rows.values().iter().map(of).collect()
}

/// After a day its user is reminded, once on whatever many nodes; after seven the manager is told that it is done and that
/// nobody decided, once too, and nothing of the answer, which stays with the user.
#[test]
fn a_decision_is_reminded_of_once_and_then_its_time_runs_out() {
    let bed = bed("late", BINDS);
    let _entered = bed.ctx.enter();
    topic(&bed);
    let (run_id, task) = waiting_for_user(&bed, "late");
    sweep_twice(&bed);
    asked_ago(&bed, &task, 23);
    sweep_twice(&bed);
    assert!(reminders(&bed).is_empty(), "not before a day");
    asked_ago(&bed, &task, 25);
    sweep_twice(&bed);
    asked_ago(&bed, &task, 6 * 24);
    sweep_twice(&bed);
    let reminded = reminders(&bed);
    assert_eq!(reminded.len(), 1, "{reminded:?}");
    let link = format!("/qapps?assist={}&assistTask={}", task.conversation_id, task.task_id);
    assert!(
        reminded[0].contains("Look, explore") && reminded[0].contains(&link),
        "{reminded:?}"
    );
    assert!(!reminded[0].contains(SECRET));
    assert!(waits(&bed, &run_id));

    asked_ago(&bed, &task, 7 * 24 + 1);
    sweep_twice(&bed);
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    let sent = last_sent("late-a");
    assert_eq!(sent.matches("did not decide in time").count(), 1, "{sent}");
    assert!(!sent.contains(SECRET), "{sent}");
    let after = tasks_of(&bed, &run_id).remove(0);
    assert_eq!(
        (after.sent_as, after.delivery),
        (Some(SentAs::Done), Some(Delivery::Withheld))
    );
    assert!(after.timed_out && after.result.contains(SECRET), "it stays to be read");
    let told = super::super::events::stored_after(&bed.facade, &run_id, 0, 1000).unwrap();
    let told: Vec<_> = told.iter().filter(|event| event.event_type == "worker.sent").collect();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].payload["timedOut"], json!(true));
}

/// A server that was down for the whole time settles at its next start, and reminds of nothing that is over.
#[test]
fn what_ran_out_while_the_server_was_down_is_settled_at_its_start() {
    let bed = bed("down7", BINDS);
    let _entered = bed.ctx.enter();
    topic(&bed);
    let (run_id, task) = waiting_for_user(&bed, "down7");
    asked_ago(&bed, &task, 9 * 24);
    super::super::lease::sweep_logged(&bed.factory);
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    assert!(tasks_of(&bed, &run_id)[0].timed_out && reminders(&bed).is_empty());
}

/// A decision as the time runs out: the first of the two stays, and the other is told so.
#[test]
fn a_decision_and_the_end_of_its_time_leave_one() {
    let bed = bed("close", BINDS);
    let _entered = bed.ctx.enter();
    for round in 0..10 {
        let (run_id, task) = waiting_for_user(&bed, "close");
        asked_ago(&bed, &task, 8 * 24);
        let together = Arc::new(Barrier::new(2));
        let mark = shown(&bed, &task);
        let decided = std::thread::scope(|scope| {
            let (factory, task, mark, at) = (&bed.factory, &task, &mark, Arc::clone(&together));
            let decided = scope.spawn(move || {
                let context = factory.new_context();
                let _entered = context.enter();
                at.wait();
                let user = Decider::scripted(USER, Channel::Drawer);
                decide(factory, &task.task_id, &user, SentAs::Send, None, mark)
            });
            together.wait();
            sweep(&bed.factory);
            decided.join().unwrap()
        });
        assert_eq!(ended(&bed, &run_id), RunState::Completed, "round {round}");
        let after = tasks_of(&bed, &run_id).remove(0);
        assert_eq!(after.timed_out, decided.is_err(), "round {round}: {decided:?}");
        assert_eq!(last_sent("close-a").contains(SECRET), decided.is_ok(), "round {round}");
        if let Err(why) = decided {
            assert!(
                matches!(&why, DecideError::Refused(why) if why.contains("ran out")),
                "{why:?}"
            );
        }
    }
}

#[test]
fn neither_is_done_where_the_conf_says_never() {
    let off = r#"<limits worker-answer-remind-hours="0" worker-answer-days="0"/>"#;
    let bed = bed("never", &format!("{BINDS}{off}"));
    let _entered = bed.ctx.enter();
    topic(&bed);
    let (run_id, task) = waiting_for_user(&bed, "never");
    asked_ago(&bed, &task, 400 * 24);
    sweep(&bed.factory);
    assert!(waits(&bed, &run_id) && reminders(&bed).is_empty());
    assert_eq!(Times::of(&bed.factory), Times::default());
    super::super::cancel_run(&bed.factory, &run_id, None).unwrap();
}
