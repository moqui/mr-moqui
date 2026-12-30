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

//! The answers of local workers that wait for their user's decision ([`super::wall`], [`super::tasks::decide`]): the user is
//! reminded once (`limits@worker-answer-remind-hours`), and when the time for it ran out (`limits@worker-answer-days`) the
//! manager is told that the task is done and no more, as if they had said so. What the worker found stays theirs to read.
//!
//! Both are done on the recovery sweep of any node, at its start too, under the lock of the manager's run as the decision
//! is, by what the row says then: each is done once, and the first of a decision and the end of the time stays.

use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::tasks::{self, Delivery, SentAs, Task, TASK, TIME};
use super::{facade_of, in_tx, now_millis, quietly, stamp};
use crate::text_of;

/// The milliseconds after which a decision is asked for again, and after which its time is over; none is never.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Times {
    pub remind: Option<i64>,
    pub over: Option<i64>,
}

impl Times {
    pub(crate) fn of(factory: &ExecutionContextFactory) -> Self {
        let llm = crate::facade(factory);
        let limits = &llm.conf().limits;
        let times = |count: u32, millis: i64| (count > 0).then(|| i64::from(count) * millis);
        Self {
            remind: times(limits.worker_answer_remind_hours, 3_600_000),
            over: times(limits.worker_answer_days, 86_400_000),
        }
    }
}

/// What is due for a decision that waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Due {
    Remind,
    Over,
}

/// What is due at `now` for `task`: the end of its time before a reminder that comes too late.
fn due(task: &Task, times: Times, now: i64) -> Option<Due> {
    let asked = task.asked.filter(|_| task.delivery == Some(Delivery::WithUser))?;
    let passed = |time: Option<i64>| time.is_some_and(|time| asked + time <= now);
    if passed(times.over) {
        return Some(Due::Over);
    }
    (task.reminded.is_none() && passed(times.remind)).then_some(Due::Remind)
}

/// Remind and settle what is due. Each is handled by itself; a failure is logged, and the next sweep tries again.
pub(crate) fn sweep(factory: &Arc<ExecutionContextFactory>) {
    let times = Times::of(factory);
    let waiting =
        facade_of(factory).and_then(|facade| Ok((quietly(|| waiting(&facade, times, now_millis()))?, facade)));
    match waiting {
        Ok((tasks, facade)) => {
            for (task_id, run_id) in tasks {
                if let Err(error) = quietly(|| look(factory, &facade, &task_id, &run_id, times)) {
                    tracing::error!(
                        "the decision on task {task_id} of agent run {run_id} was not looked after: {error}"
                    );
                }
            }
        }
        Err(error) => tracing::error!("the answers that wait for a decision could not be read: {error}"),
    }
}

/// The tasks with something due, and their managers' runs, the longest waiting first.
fn waiting(facade: &EntityFacade, times: Times, now: i64) -> Result<Vec<(String, String)>, Error> {
    let since = |time: i64| Condition::less_equal("askedDate", stamp(now - time));
    let over = times.over.map(since);
    let remind = times
        .remind
        .map(|time| Condition::and(vec![Condition::is_null("remindedDate"), since(time)]));
    let due: Vec<Condition> = over.into_iter().chain(remind).collect();
    if due.is_empty() {
        return Ok(Vec::new());
    }
    let rows = facade
        .find(TASK)?
        .condition(tasks::native_task())
        .eq("deliveryStatusId", Value::string(Delivery::WithUser.status_id()))
        .condition(Condition::or(due))
        .order_by("askedDate", false)
        .order_by("taskId", false)
        .limit(super::lease::SWEEP_MAX)
        .disable_authz()
        .list()?;
    Ok(rows
        .values()
        .iter()
        .filter_map(|row| Some((text_of(row, "taskId")?, text_of(row, "parentRunId")?)))
        .collect())
}

/// Do what is due for a task, by its row as it is once its manager's run is held.
fn look(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    task_id: &str,
    run_id: &str,
    times: Times,
) -> Result<(), Error> {
    let done = in_tx(facade, || {
        tasks::hold(facade, run_id)?;
        let Some(mut task) = tasks::load(facade, task_id)? else {
            return Ok(None);
        };
        let now = now_millis();
        let due = due(&task, times, now);
        match due {
            Some(Due::Over) => {
                task.set(
                    facade,
                    vec![
                        ("deliveryStatusId", Value::string(Delivery::Pending.status_id())),
                        ("sentAs", Value::string(SentAs::Done.as_str())),
                        ("decisionChannel", Value::string(TIME)),
                        ("decisionDate", stamp(now)),
                    ],
                )?;
                tasks::news(facade, &task, &task.user_id())?;
            }
            Some(Due::Remind) => {
                task.set(facade, vec![("remindedDate", stamp(now))])?;
                // its rows are of this transaction, so the mark and the reminder are kept together or not at all
                remind(&task, times)?;
            }
            None => {}
        }
        Ok(due)
    })?;
    if done == Some(Due::Over) {
        let payload = json!({"taskId": task_id, "sentAs": SentAs::Done.as_str(), "timedOut": true});
        super::workers::tell(factory, facade, run_id, "worker.sent", &payload);
        super::waits::tasks_moved(factory, facade, run_id);
    }
    Ok(())
}

/// The reminder: that an answer waits, of which task by the title its manager gave it, and the link to the decision. No
/// word of the worker's.
fn remind(task: &Task, times: Times) -> Result<(), Error> {
    let link = crate::approval::card_path(&task.conversation_id, &task.task_id);
    let message = json!({"kind": "workerAnswer", "conversationId": task.conversation_id, "taskId": task.task_id,
        "until": task.asked.zip(times.over).map(|(asked, over)| asked + over)});
    let title = format!(
        "The answer of a worker waits for your decision: {}",
        crate::tools::format::cut(&task.title, 120)
    );
    let mut notice = crate::trigger::inbox_message(&[task.user_id()], &title, &message);
    notice.link(link).reason("reminder").send()?;
    Ok(())
}

#[cfg(test)]
#[path = "answers_tests.rs"]
mod tests;
