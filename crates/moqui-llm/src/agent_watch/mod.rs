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

//! What agents watch for changes (the `watch` tool, docs/ai/Assist.md "Watching for changes"; plans/archive/Entity-Watch.md 9
//! to 11): a record, a wiki page, a sheet or a screen. The rows are `moqui.agent.AgentWatch`.
//!
//! - [`target`] looks at what is watched as the watch's user: whether they may see it, which records it is of, and what
//!   it is now as hashes.
//! - [`keeper`] waits on every server for the changes Entity Watch finds, bundles them and records them on the rows.
//! - [`tell`] tells the agent: at its next step, or as what ends its wait.
//! - [`wake`] starts a turn of a conversation that has none, where the watch asked for it.
//! - [`outside`] is all of it for an agent of another program, which calls the MCP server: its watches belong to its
//!   connection, and it asks for the changes.
//! - [`endpoint`] wakes such an agent where an administrator set an address for its connection.

pub(crate) mod endpoint;
pub mod keeper;
pub(crate) mod outside;
pub(crate) mod target;
pub(crate) mod tell;
pub(crate) mod wake;

use std::sync::Arc;
use std::time::Duration;

use moqui_core::context::conf_env::{setting, switch_on};
use moqui_core::context::{AgentOrigin, ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::watch;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde::{Deserialize, Serialize};

use crate::run::{in_tx, load_run, narrow, now_millis, quietly, stamp};
use crate::tools::{Classification, ToolPolicy};
use crate::{int_of, millis_of, text_of};
use outside::Connection;
use target::{Mark, Target};

pub(crate) const WATCH: &str = "moqui.agent.AgentWatch";
/// The tool's name.
pub(crate) const TOOL: &str = "watch";
/// The permission to watch any record, with no screen that shows it.
pub(crate) const WATCH_ALL: &str = "AgentWatchAll";
/// The most changes kept until they are told; past it the last one takes in what comes.
const CHANGES: usize = 20;
/// The most people and agents named of one change.
const PEOPLE: usize = 10;

/// `llm-facade/agent-watch`, as it is now.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Settings {
    pub enabled: bool,
    pub quiet: Duration,
    pub longest_quiet: Duration,
    pub hours: i64,
    pub max_hours: i64,
    pub max_per_user: usize,
    pub wakes_per_hour: usize,
    pub wakes_per_day: usize,
    pub wakes_unattended: usize,
}

impl Settings {
    pub(crate) fn now() -> Self {
        let number = |name: &str, default: u32| -> u32 {
            let text = setting(&format!("llm-facade/agent-watch@{name}"));
            text.parse().unwrap_or_else(|_| {
                if !text.is_empty() {
                    tracing::error!("llm-facade/agent-watch@{name} is no number ({text}), so it is {default}");
                }
                default
            })
        };
        let seconds = |name: &str, default: u32| Duration::from_secs(u64::from(number(name, default)));
        let quiet = seconds("quiet-seconds", 5);
        let max_hours = i64::from(number("max-hours", 168)).max(1);
        Self {
            enabled: switch_on(&setting("llm-facade/agent-watch@enabled")),
            quiet,
            longest_quiet: seconds("longest-quiet-seconds", 60).max(quiet),
            hours: i64::from(number("hours", 24)).clamp(1, max_hours),
            max_hours,
            max_per_user: number("max-per-user", 50) as usize,
            wakes_per_hour: number("wakes-per-hour", 6) as usize,
            wakes_per_day: number("wakes-per-day", 24) as usize,
            wakes_unattended: number("wakes-unattended", 20) as usize,
        }
    }
}

/// Who made a change: a person, or an agent at work for one. None of either where it is not known.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Who {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

/// A change that was not told yet.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Told {
    /// Its place among the changes of its watch (`changeSeq` as it was kept), and that of the first it was joined of.
    #[serde(default)]
    pub seq: i64,
    #[serde(default)]
    pub from: i64,
    /// Epoch milliseconds of the last of it.
    pub at: i64,
    pub who: Vec<Who>,
    pub times: usize,
    /// The headings' hashes of a page's sections that differ.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<String>,
    /// The hashes of those who began to work on a section of it ([`target::Mark::taken`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub taken: Vec<String>,
    /// Sections that are gone.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub removed: usize,
    /// The names of a record's fields.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<String>,
    /// What was watched is not there any more.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
    /// How many changes of it are too old to say more of than that they were ([`Self::after`]).
    #[serde(skip)]
    pub old: usize,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde calls it so
fn is_zero(count: &usize) -> bool {
    *count == 0
}

impl Told {
    /// Take in `more`, which came after.
    fn join(&mut self, more: Told) {
        self.seq = self.seq.max(more.seq);
        self.at = self.at.max(more.at);
        self.times += more.times;
        self.old += more.old;
        (self.removed, self.gone) = (self.removed + more.removed, more.gone);
        fn into<T: PartialEq>(all: &mut Vec<T>, more: Vec<T>, most: usize) {
            for one in more {
                if !all.contains(&one) {
                    all.push(one);
                }
            }
            // the last are of more use than the first
            all.drain(..all.len().saturating_sub(most));
        }
        into(&mut self.who, more.who, PEOPLE);
        into(&mut self.sections, more.sections, 100);
        into(&mut self.taken, more.taken, PEOPLE);
        into(&mut self.fields, more.fields, 100);
    }

    /// What of it came after the change numbered `told`: none, all, or of one joined of changes before and after, their
    /// number alone, as whose and what they were is not known apart.
    pub(crate) fn after(&self, told: i64) -> Option<Self> {
        if self.seq <= told {
            return None;
        }
        if self.from == 0 || self.from > told {
            return Some(self.clone());
        }
        let old = usize::try_from(self.seq - told).unwrap_or(1);
        Some(Self {
            seq: self.seq,
            from: told + 1,
            at: self.at,
            times: old,
            gone: self.gone,
            old,
            ..Self::default()
        })
    }
}

/// Why a watch ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EndReason {
    /// By the agent, or by its user.
    Stopped,
    Expired,
    /// The user may not see it any more, or it is not there.
    Refused,
    /// Its conversation or its user's account was closed.
    Closed,
}

impl EndReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            EndReason::Stopped => "stopped",
            EndReason::Expired => "expired",
            EndReason::Refused => "refused",
            EndReason::Closed => "closed",
        }
    }
}

/// A row of [`WATCH`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WatchRow {
    pub watch_id: String,
    pub user_id: String,
    /// Empty for one of an agent outside.
    pub conversation_id: String,
    pub run_id: String,
    /// The connection of an agent outside ([`outside`]) whose watch it is, and the scope of its credential.
    pub caller: Option<String>,
    pub scope: Option<String>,
    /// The changes made over that connection are told too, as several agents share it.
    pub own: bool,
    pub target: Target,
    pub wake: bool,
    pub expires: i64,
    pub ended: Option<String>,
    pub change_seq: i64,
    pub told_seq: i64,
    /// The change of which the user's inbox said that it waits for them.
    pub inbox_seq: i64,
    /// The last change that an agent outside was woken for.
    pub wake_seq: i64,
    pub mark: Mark,
    pub mark_date: i64,
    pub checked: i64,
    pub changes: Vec<Told>,
}

impl WatchRow {
    pub(crate) fn of(row: &EntityValue) -> Self {
        let text = |name: &str| text_of(row, name).unwrap_or_default();
        let at = |name: &str| row.get(name).and_then(millis_of).unwrap_or(0);
        Self {
            watch_id: text("agentWatchId"),
            user_id: text("userId"),
            conversation_id: text("conversationId"),
            run_id: text("agentRunId"),
            caller: text_of(row, "callerId"),
            scope: text_of(row, "narrowScope"),
            own: text("tellOwn") == "Y",
            target: Target::of(row),
            wake: text("wake") == "Y",
            expires: at("expireDate"),
            ended: text_of(row, "endReason"),
            change_seq: int_of(row, "changeSeq").unwrap_or(0),
            told_seq: int_of(row, "toldSeq").unwrap_or(0),
            inbox_seq: int_of(row, "inboxSeq").unwrap_or(0),
            wake_seq: int_of(row, "wakeSeq").unwrap_or(0),
            mark: serde_json::from_str(&text("markText")).unwrap_or_default(),
            mark_date: at("markDate"),
            checked: at("checkedDate"),
            changes: serde_json::from_str(&text("changesJson")).unwrap_or_default(),
        }
    }

    /// Whether the agent has something to be told of it.
    pub(crate) fn has_news(&self) -> bool {
        self.change_seq > self.told_seq
    }

    /// Whose rights it has.
    pub(crate) fn asker(&self) -> Asker {
        match &self.caller {
            Some(caller) => Asker::Outside(Connection {
                user_id: self.user_id.clone(),
                id: caller.clone(),
                scope: self.scope.clone(),
            }),
            None => Asker::Run(self.run_id.clone()),
        }
    }
}

/// Who asked for a watch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Asker {
    /// The agent of this server at work in this run.
    Run(String),
    /// An agent of another program.
    Outside(Connection),
}

/// What a look is made with: the agent and its run, if any.
pub(crate) struct As {
    pub agent_id: String,
    pub run_id: Option<String>,
    /// The role groups that bound an agent outside, as they do its other calls; empty for no bound.
    pub roles: Vec<String>,
}

/// Whether agents may watch at all now: it is on, and so is Entity Watch, which finds the changes.
pub(crate) fn enabled(facade: &EntityFacade) -> bool {
    Settings::now().enabled && facade.watches().settings().enabled
}

/// The watches of a conversation, the oldest first; without those that ended and were told.
pub(crate) fn of_conversation(facade: &EntityFacade, conversation_id: &str) -> Result<Vec<WatchRow>, Error> {
    let rows = facade
        .find(WATCH)?
        .eq("conversationId", Value::string(conversation_id))
        .order_by("agentWatchId", false)
        .disable_authz()
        .list()?;
    let watches = rows.values().iter().map(WatchRow::of);
    Ok(watches
        .filter(|watch| watch.ended.is_none() || watch.has_news())
        .collect())
}

/// What a user's agents watch now, the newest first.
pub(crate) fn of_user(facade: &EntityFacade, user_id: &str) -> Result<Vec<WatchRow>, Error> {
    let rows = facade
        .find(WATCH)?
        .eq("userId", Value::string(user_id))
        .condition(Condition::is_null("endedDate"))
        .order_by("agentWatchId", true)
        .disable_authz()
        .list()?;
    Ok(rows.values().iter().map(WatchRow::of).collect())
}

/// What a wait for a change comes to now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Waited {
    /// The agent of the conversation has something to be told.
    News,
    Nothing,
    /// Nothing is watched any more, so nothing would come.
    Over,
}

/// What came of what a conversation watches.
pub(crate) fn waited(facade: &EntityFacade, conversation_id: &str) -> Result<Waited, Error> {
    let watches = of_conversation(facade, conversation_id)?;
    Ok(if watches.iter().any(WatchRow::has_news) {
        Waited::News
    } else if watches.is_empty() || !enabled(facade) {
        Waited::Over
    } else {
        Waited::Nothing
    })
}

/// Run `body` on the row of `watch_id` as it is under its lock, in a transaction; none for one that is gone.
pub(crate) fn on_row<T>(
    facade: &EntityFacade,
    watch_id: &str,
    body: impl FnOnce(&mut EntityValue, WatchRow) -> Result<T, Error>,
) -> Result<Option<T>, Error> {
    quietly(|| {
        in_tx(facade, || {
            let row = facade
                .find(WATCH)?
                .eq("agentWatchId", Value::string(watch_id))
                .for_update(true)
                .disable_authz()
                .one()?;
            let Some(mut row) = row else { return Ok(None) };
            let watch = WatchRow::of(&row);
            body(&mut row, watch).map(Some)
        })
    })
}

/// Put `change` on a row that is locked, for the agent to be told of.
fn add_change(row: &mut EntityValue, watch: &WatchRow, mut change: Told) -> Result<(), Error> {
    let mut changes = watch.changes.clone();
    change.seq = watch.change_seq + 1;
    change.from = change.seq;
    row.set("changeDate", stamp(change.at));
    changes.push(change);
    // the two oldest become one, so that one who was told of the last few hears of what came after those alone
    if changes.len() > CHANGES {
        let mut first = changes.remove(0);
        first.join(changes.remove(0));
        changes.insert(0, first);
    }
    let text = serde_json::to_string(&changes).map_err(|error| Error::new(error.to_string()))?;
    row.set("changesJson", Value::string(text));
    row.set("changeSeq", Value::I64(watch.change_seq + 1));
    Ok(())
}

/// End a watch. One that ended by itself is told to its agent, once. Out: false when it had ended.
pub(crate) fn end(facade: &EntityFacade, watch_id: &str, why: EndReason) -> Result<bool, Error> {
    let ended = on_row(facade, watch_id, |row, watch| {
        if watch.ended.is_some() {
            return Ok(false);
        }
        row.set("endedDate", stamp(now_millis()));
        row.set("endReason", Value::string(why.as_str()));
        row.set("markText", Value::Null);
        if matches!(why, EndReason::Expired | EndReason::Refused) {
            row.set("changeSeq", Value::I64(watch.change_seq + 1));
        } else if watch.caller.is_none() {
            row.set("toldSeq", Value::I64(watch.change_seq));
            row.set("changesJson", Value::Null);
        }
        row.update(facade)?;
        Ok(true)
    })?;
    // what a preview ends goes on: its row is as it was once the preview is undone
    if !facade.sim_active() {
        facade.watches().stand_down(watch_id);
    }
    Ok(ended.unwrap_or(false))
}

/// End what a conversation watches: it was archived, or its user stopped it.
pub(crate) fn end_all(facade: &EntityFacade, conversation_id: &str, why: EndReason) -> Result<usize, Error> {
    let mut ended = 0;
    for watch in quietly(|| of_conversation(facade, conversation_id))? {
        if watch.ended.is_none() && end(facade, &watch.watch_id, why)? {
            ended += 1;
        }
    }
    Ok(ended)
}

/// Remove the rows of a conversation that is deleted, in the transaction in place.
pub(crate) fn delete_of(facade: &EntityFacade, conversation_id: &str) -> Result<(), Error> {
    facade
        .find(WATCH)?
        .eq("conversationId", Value::string(conversation_id))
        .delete_all()?;
    Ok(())
}

/// How many watches a user's agents have now.
pub(crate) fn count_of(facade: &EntityFacade, user_id: &str) -> Result<i64, Error> {
    facade
        .find(WATCH)?
        .eq("userId", Value::string(user_id))
        .condition(Condition::is_null("endedDate"))
        .disable_authz()
        .count()
}

/// Run `body` as the user of a watch, on this thread and in a context of its own: with the agent of the run that asked
/// for the watch, and narrowed as that run is; for an agent outside, as its connection is. None when it may not be: the
/// run is gone or the connection ended, the user's account is closed, they may not use agents any more, or the agent may
/// not watch: its policy or its user turned the tool off.
///
/// # Errors
///
/// Returns an error when who it is cannot be read.
pub(crate) fn as_watcher<T>(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    asker: &Asker,
    body: impl FnOnce(&As) -> T,
) -> Result<Option<T>, Error> {
    // what is watched of what they read counts from here on, for a right that is taken away while they are looked up
    let _rights = watch::read::begin_request(facade);
    // the user, what is needed of them, the agent and what bounds it
    let (user_id, needs, origin, roles) = match asker {
        Asker::Run(run_id) => {
            let Some(run) = quietly(|| load_run(facade, run_id))? else {
                return Ok(None);
            };
            // an account of an agent's own needs no permission to be one, as at its steps
            let needs: &[&str] = if run.run_as_user_id.is_none() {
                &["AgentUse"]
            } else {
                &[]
            };
            let origin = AgentOrigin {
                agent_id: run.agent_id.clone(),
                run_id: Some(run.run_id.clone()),
                withheld: narrow::for_run(&run)?,
                floor_scope: run.narrow_scope.clone(),
                mesh_session: quietly(|| moqui_core::service::mesh_admin::run_mark(facade, run_id)),
            };
            (run.acting_user().to_string(), needs, origin, Vec::new())
        }
        Asker::Outside(connection) => {
            let Some((origin, roles)) = outside::origin(factory, facade, connection)? else {
                return Ok(None);
            };
            (
                connection.user_id.clone(),
                &["AgentUse", "McpServerUse"][..],
                origin,
                roles,
            )
        }
    };
    let off = origin.withheld.as_ref().is_some_and(|held| held.tools.contains(TOOL));
    let policy = quietly(|| ToolPolicy::load(facade, &origin.agent_id))?;
    if off || !policy.rule_as(TOOL, Classification::Read).offered {
        return Ok(None);
    }
    // read here, where a failure is one: entering the user says no more than that it was not possible
    if quietly(|| moqui_core::user::user_account_closed(&user_id))? {
        return Ok(None);
    }
    let who = As {
        agent_id: origin.agent_id.clone(),
        run_id: origin.run_id.clone(),
        roles,
    };
    // one with no context at all (the keeper's thread) has one now
    let context = ExecutionContext::with_current(|_| ())
        .is_none()
        .then(|| factory.new_context());
    let _entered = context.as_ref().map(ExecutionContext::enter);
    let out = moqui_core::user::as_user(&user_id, || {
        ExecutionContext::with_current(|ec| ec.set_agent_origin(Some(origin)));
        for permission in needs {
            if !moqui_core::user::has_permission(permission)? {
                return Ok(None);
            }
        }
        Ok(Some(body(&who)))
    });
    out.unwrap_or_else(|| {
        Err(Error::new(format!(
            "the user {user_id} of a watch could not be entered"
        )))
    })
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
