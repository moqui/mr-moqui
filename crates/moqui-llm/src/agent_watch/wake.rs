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

//! A change that starts a turn: a watch that asked for it (`wake`), in a conversation with no run at work. It is one the
//! user sits at (the drawer, the terminal client), as its writes ask them. The turn begins with the note of what changed
//! ([`super::tell`]) and has no user's message, so nothing in it counts as the user's words.
//!
//! What holds agents that wake each other: an agent's own change wakes no one of its conversation; at most
//! `wakes-per-hour` turns an hour and `wakes-unattended` in a row with nothing from the user; none after a turn the user
//! stopped, none after three that failed, none past half of the user's quota, and none that would take the last of the runs the
//! user may have at once. A change that starts no turn waits, and is told when the user writes.

use std::sync::Arc;

use moqui_core::context::{ErrorKind, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::tell::{say, Said};
use super::{as_watcher, of_conversation, on_row, Settings, WatchRow};
use crate::prompt::Surface;
use crate::run::{
    load_run, now_millis, quietly, start_run, AgentDef, RunRow, RunState, StartRequest, CONVERSATION, RUN,
};
use crate::{millis_of, text_of};

/// What the client request id of a woken run begins with: it says that no user started it.
pub(crate) const WOKEN: &str = "watch:";
/// Woken turns in a row that failed, after which none is started.
const FAILURES: usize = 3;

/// What a run that a change starts is made with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Woken {
    /// The watches it is told of, each up to which change.
    pub(crate) told: Vec<(String, i64)>,
}

/// What came of [`wake`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Woke {
    Started,
    /// There is nothing to start, or not now.
    Not,
    /// Changes wait for the user, as no turn is started any more until they write.
    Held,
}

struct Before {
    woken: bool,
    submitted: i64,
    state: RunState,
}

/// The last runs of a conversation, the newest first.
fn runs_before(facade: &EntityFacade, conversation_id: &str, most: usize) -> Result<Vec<Before>, Error> {
    let rows = facade
        .find(RUN)?
        .eq("conversationId", Value::string(conversation_id))
        .order_by("submittedDate", true)
        .order_by("agentRunId", true)
        .limit(i64::try_from(most).unwrap_or(i64::MAX))
        .disable_authz()
        .list()?;
    let before = rows.values().iter().map(|row| {
        let run = RunRow::of(row);
        Before {
            woken: run.woken,
            submitted: row.get("submittedDate").and_then(millis_of).unwrap_or(0),
            state: run.state,
        }
    });
    Ok(before.collect())
}

/// Whether the last run of a conversation was begun by a change.
pub(crate) fn began_last(facade: &EntityFacade, conversation_id: &str) -> Result<bool, Error> {
    Ok(runs_before(facade, conversation_id, 1)?
        .first()
        .is_some_and(|run| run.woken))
}

/// Whether the runs before allow one more that nobody asked for.
fn allowed(before: &[Before], settings: &Settings, now: i64) -> Woke {
    let hour = now - 3_600_000;
    if before.iter().filter(|run| run.woken && run.submitted > hour).count() >= settings.wakes_per_hour {
        return Woke::Not;
    }
    // the user stopped the last one, whoever began it
    if before.first().is_some_and(|run| run.state == RunState::Canceled) {
        return Woke::Held;
    }
    let row: Vec<&Before> = before.iter().take_while(|run| run.woken).collect();
    let failed = row.iter().take_while(|run| run.state == RunState::Failed).count();
    if row.len() >= settings.wakes_unattended || failed >= FAILURES {
        return Woke::Held;
    }
    Woke::Started
}

/// The conversation `conversation_id` and its surface, when a change may start a turn of it at all: the settings allow that,
/// and it is one the user sits at, not archived, no other agent's work and not private. What is so for the moment only (a run
/// at work, a quota) is no part of it.
fn wakeable(
    facade: &EntityFacade,
    settings: &Settings,
    conversation_id: &str,
) -> Result<Option<(EntityValue, Surface)>, Error> {
    if settings.wakes_per_hour == 0 || settings.wakes_unattended == 0 {
        return Ok(None);
    }
    let conversation = quietly(|| {
        facade
            .find(CONVERSATION)?
            .eq("conversationId", Value::string(conversation_id))
            .disable_authz()
            .one()
    })?;
    let Some(conversation) = conversation else {
        return Ok(None);
    };
    let surface = text_of(&conversation, "surfaceEnumId").and_then(|id| Surface::parse(&id));
    let Some(surface) = surface.filter(|surface| matches!(surface, Surface::Drawer | Surface::Tui)) else {
        return Ok(None);
    };
    if text_of(&conversation, "statusId").as_deref() != Some("AgcActive")
        || text_of(&conversation, "parentRunId").is_some()
        || crate::private::is_private(facade, conversation_id)
    {
        return Ok(None);
    }
    // an agent the user is offered no more starts nothing, and is not tried again for each change
    let text = |field: &str| text_of(&conversation, field).unwrap_or_default();
    let agent = quietly(|| AgentDef::load(facade, &text("agentId")))?;
    if agent.is_some_and(|agent| !agent.offered_to(&text("userId"))) {
        return Ok(None);
    }
    Ok(Some((conversation, surface)))
}

/// Whether a change may start a turn of `conversation_id` ([`wakeable`]), as its agent is told when it asks for that.
///
/// # Errors
///
/// Returns an error when the conversation cannot be read.
pub(crate) fn may_wake(facade: &EntityFacade, conversation_id: &str) -> Result<bool, Error> {
    Ok(wakeable(facade, &Settings::now(), conversation_id)?.is_some())
}

/// Start a turn of `conversation_id` for the changes it was not told of, where a watch asked for that and nothing is
/// against it.
///
/// # Errors
///
/// Returns an error when it cannot be read or started; it is tried again.
pub(crate) fn wake(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    conversation_id: &str,
) -> Result<Woke, Error> {
    let settings = Settings::now();
    let watches = quietly(|| of_conversation(facade, conversation_id))?;
    let news: Vec<WatchRow> = watches.into_iter().filter(WatchRow::has_news).collect();
    // that a watch ended is told with what comes next, and is no reason for a turn
    let Some(asked) = news.iter().rev().find(|watch| watch.wake && watch.ended.is_none()) else {
        return Ok(Woke::Not);
    };
    let Some((conversation, surface)) = wakeable(facade, &settings, conversation_id)? else {
        return Ok(Woke::Not);
    };
    if let Some(active) = text_of(&conversation, "activeRunId") {
        // it is told at its next step, or this is asked again when it ended
        if quietly(|| load_run(facade, &active))?.is_some_and(|run| !run.state.is_terminal()) {
            return Ok(Woke::Not);
        }
    }
    let now = now_millis();
    let most = settings.wakes_per_hour.max(settings.wakes_unattended) + 1;
    match allowed(&quietly(|| runs_before(facade, conversation_id, most))?, &settings, now) {
        Woke::Started => {}
        other => return Ok(other),
    }
    let user_id = text_of(&conversation, "userId").unwrap_or_default();
    let limits = crate::facade(factory).conf().limits.clone();
    // the last of the runs the user may have at once is theirs, not one that nobody asked for
    let open = quietly(|| crate::run::open_runs(facade, &user_id))?;
    if limits.user_open_runs > 0 && open > 0 && open + 1 >= i64::from(limits.user_open_runs) {
        return Ok(Woke::Not);
    }
    let quota = quietly(|| crate::usage::check_quota(facade, &limits, &user_id, "agent", now))?;
    let half = quota
        .limit
        .max_tokens
        .is_some_and(|max| quota.used.counted_tokens() >= max / 2)
        || quota
            .limit
            .max_cost
            .is_some_and(|max| quota.used.counted_cost() * rust_decimal::Decimal::TWO >= max);
    if half || quota.exceeded.is_some() {
        return Ok(Woke::Held);
    }
    let Some(Said { text, told }) = say(factory, facade, &news)? else {
        return Ok(Woke::Not);
    };
    let last = quietly(|| crate::run::last_run(facade, conversation_id))?;
    let request = StartRequest {
        user_id,
        agent_id: text_of(&conversation, "agentId").unwrap_or_default(),
        surface,
        conversation_id: Some(conversation_id.to_string()),
        text: format!(
            "{text}\nThis change started your turn, and the user wrote nothing: do what you set the watch for and no more, then end \
             your turn. The watch goes on. If there is nothing to do, say so in a line."
        ),
        client_request_id: Some(format!("{WOKEN}{}:{}", asked.watch_id, asked.change_seq)),
        client_caps: last.as_ref().map(|run| run.caps.iter().map(str::to_string).collect()),
        woken: Some(Woken { told }),
        ..StartRequest::default()
    };
    let started = as_watcher(factory, facade, &asked.asker(), |_| start_run(factory, &request))?;
    match started {
        None => Ok(Woke::Not),
        Some(Ok(started)) if started.existing => Ok(Woke::Not),
        Some(Ok(started)) => {
            tracing::info!(
                "conversation {conversation_id} was woken for a change: run {}",
                started.run_id
            );
            Ok(Woke::Started)
        }
        // too many runs at once: tried again
        Some(Err(error)) if ErrorKind::of(&error) == ErrorKind::Tarpit => Ok(Woke::Not),
        Some(Err(error)) => Err(error),
    }
}

/// Whether the user is to be told now that the changes of `conversation_id` wait for them: once for those they were not told
/// of, whichever server asks.
fn claim_inbox(facade: &EntityFacade, conversation_id: &str) -> Result<bool, Error> {
    let watches = quietly(|| of_conversation(facade, conversation_id))?;
    let said = |watch: &WatchRow| watch.inbox_seq > watch.told_seq;
    if watches.iter().any(said) {
        return Ok(false);
    }
    let Some(watch) = watches.iter().rev().find(|watch| watch.wake && watch.has_news()) else {
        return Ok(false);
    };
    let claimed = on_row(facade, &watch.watch_id, |stored, present| {
        if said(&present) || !present.has_news() {
            return Ok(false);
        }
        stored.set("inboxSeq", Value::I64(present.change_seq));
        stored.update(facade)?;
        Ok(true)
    })?;
    Ok(claimed.unwrap_or(false))
}

/// Tell the user, in their agent inbox, that changes wait for them in a conversation that is not woken any more.
pub(crate) fn say_held(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, conversation_id: &str) {
    match claim_inbox(facade, conversation_id) {
        Ok(true) => {}
        Ok(false) => return,
        Err(error) => {
            tracing::error!("whether the user of {conversation_id} knows that changes wait was not read: {error}");
            return;
        }
    }
    let row = quietly(|| {
        facade
            .find(CONVERSATION)?
            .eq("conversationId", Value::string(conversation_id))
            .disable_authz()
            .one()
    });
    let row = match row {
        Ok(Some(row)) => row,
        Ok(None) => return,
        Err(error) => {
            tracing::error!("conversation {conversation_id} was not read to say that changes wait: {error}");
            return;
        }
    };
    let user_id = text_of(&row, "userId").unwrap_or_default();
    let message = json!({"kind": "watch", "conversationId": conversation_id,
        "detail": "What it watches changed, and it starts no more turns by itself until you write to it."});
    quietly(|| {
        crate::trigger::inbox(
            factory,
            &[user_id],
            "Changes wait for you in an Assist conversation",
            &message,
        );
    });
}

#[cfg(test)]
mod tests {
    use super::{allowed, Before, Settings, Woke};
    use crate::run::RunState;

    #[test]
    fn turns_nobody_asked_for_come_to_an_end() {
        let settings = Settings {
            wakes_per_hour: 3,
            wakes_unattended: 4,
            ..Settings::now()
        };
        let now = 100 * 3_600_000;
        let run = |woken: bool, hours: i64, state: RunState| Before {
            woken,
            submitted: now - hours * 3_600_000 - 1,
            state,
        };
        let done = |woken, hours| run(woken, hours, RunState::Completed);
        assert_eq!(allowed(&[], &settings, now), Woke::Started);
        // as many as may be in an hour, then one more an hour later
        let mut before = vec![done(true, 0), done(true, 0), done(true, 0), done(false, 0)];
        assert_eq!(allowed(&before, &settings, now), Woke::Not);
        assert_eq!(allowed(&before, &settings, now + 3_600_000), Woke::Started);
        // as many as may follow each other, until the user writes
        before.insert(0, done(true, 0));
        assert_eq!(allowed(&before, &settings, now + 9_000_000), Woke::Held);
        before.insert(0, done(false, 0));
        assert_eq!(allowed(&before, &settings, now + 9_000_000), Woke::Started);
        // after one the user stopped, and after three that failed
        assert_eq!(allowed(&[run(true, 5, RunState::Canceled)], &settings, now), Woke::Held);
        let failed = || run(true, 5, RunState::Failed);
        assert_eq!(
            allowed(&[failed(), failed(), done(true, 6)], &settings, now),
            Woke::Started
        );
        assert_eq!(allowed(&[failed(), failed(), failed()], &settings, now), Woke::Held);
    }
}
