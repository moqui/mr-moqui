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

//! Retention of the run engine's data (`clean#AgentData`, the job `clean_AgentData_daily`; plans/archive/LLM-A2A-Assist2.md
//! AS13).
//!
//! A conversation of the native engine whose last message is older than `llm-facade/retention@conversation-days` goes
//! with its runs and everything they wrote: steps, events, inputs, tool calls and their spilled results, approvals,
//! questions, hand-offs, push configs and notifications, remote tasks, artifacts and their files, and its messages and
//! their files. A run with no conversation (a trigger's, an A2A task's, an AI task's) goes the same way once it ended
//! `run-days` before. 0 keeps them.
//!
//! A private conversation ([`crate::private`]) goes first, `private-days` after its last message or after it was made
//! private, the later of the two, with its workers' conversations and whatever an evaluation has of it.
//!
//! What stays: a conversation with a run that has not ended, and one with a run an evaluation cites
//! (`AgentExperimentResult`, `AgentScore`); a harness engine's conversations (Agent Code keeps its own); and the audit
//! log, lessons, memories, skill uses, `LlmCall` and the usage rollup, whose reference to a deleted run or conversation
//! stays as it is (none is a foreign key).
//!
//! Each conversation, and each run with no conversation, is deleted in a transaction of its own: one that fails is
//! logged by id and the rest go on, and it is tried again on the next run. Files are removed after the commit; a file
//! that cannot be removed is logged. The work stops at its deadline and the next run goes on from there.

use std::time::Instant;

use moqui_core::context::ExecutionContext;
use moqui_core::context::ResourceFacade;
use moqui_core::entity::EntityFacade;
use moqui_core::transaction::TransactionAttribute;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::run::{RunState, CONVERSATION, INPUT, MESSAGE, PART, QUESTION, RUN, TOOL_CALL};
use crate::text_of;

const DAY: i64 = 86_400_000;
/// `llm-facade/retention@private-days` as it is by default.
const PRIVATE_DAYS: u32 = 7;
/// Rows read a page at a time.
const PAGE: i64 = 100;

const STEP: &str = "moqui.agent.AgentRunStep";
const EVENT: &str = "moqui.agent.AgentRunEvent";
const APPROVAL: &str = "moqui.agent.AgentApproval";
const HANDOFF: &str = "moqui.agent.AgentHandoff";
const PUSH_DELIVERY: &str = "moqui.agent.AgentPushDelivery";
const PUSH_CONFIG: &str = "moqui.agent.AgentPushConfig";
const REMOTE_TASK: &str = "moqui.agent.AgentRemoteTask";
const ARTIFACT: &str = "moqui.agent.AgentArtifact";
const ARTIFACT_PART: &str = "moqui.agent.AgentArtifactPart";
const DATASET_ITEM: &str = "moqui.agent.AgentDatasetItem";
const AUDIT_FACET: &str = "moqui.agent.AgentSelfAuditFacet";
const AUDIT_ITEM: &str = "moqui.agent.AgentSelfAuditItem";
/// The entities of evaluation history whose runs are kept.
const CITING: [&str; 2] = ["moqui.agent.AgentExperimentResult", "moqui.agent.AgentScore"];
/// The entities that hang off a run by `runId` alone, deleted with it in this order.
const RUN_CHILDREN: [&str; 11] = [
    STEP,
    EVENT,
    INPUT,
    TOOL_CALL,
    APPROVAL,
    QUESTION,
    HANDOFF,
    PUSH_DELIVERY,
    PUSH_CONFIG,
    REMOTE_TASK,
    // whose shared screen it looked at in a call, and for whom (crate::call_look)
    "moqui.call.CallAssistLook",
];

/// How long each kind is kept, in days; 0 keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retention {
    pub run_days: u32,
    pub conversation_days: u32,
    pub private_days: u32,
}

impl Retention {
    /// `llm-facade/retention`, read when the job runs (a live setting).
    #[must_use]
    pub fn from_conf() -> Self {
        let days = |attribute: &str, default: u32| {
            let text = moqui_core::context::conf_env::setting(&format!("llm-facade/retention@{attribute}"));
            text.trim().parse::<u32>().unwrap_or(default)
        };
        Self {
            run_days: days("run-days", 90),
            conversation_days: days("conversation-days", 365),
            private_days: days("private-days", PRIVATE_DAYS),
        }
    }
}

/// What a clean removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cleaned {
    pub conversations: u64,
    pub runs: u64,
    /// Conversations and runs whose delete failed (logged; tried again next time).
    pub failed: u64,
    /// The deadline passed with more to do.
    pub stopped_early: bool,
}

/// Delete the conversations and runs past `retention` as of `now` (epoch milliseconds), until `deadline`.
/// `resources` removes their files; without it the files stay.
///
/// # Errors
///
/// Returns an error only when a page of candidates cannot be read; a failed delete is logged and counted.
pub fn clean(
    facade: &EntityFacade,
    resources: Option<&ResourceFacade>,
    retention: Retention,
    now: i64,
    deadline: Instant,
) -> Result<Cleaned, Error> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut cleaned = Cleaned::default();
    if retention.private_days > 0 {
        let cutoff = stamp(now - i64::from(retention.private_days) * DAY);
        let made = Condition::or(vec![
            Condition::is_null("privateDate"),
            Condition::less("privateDate", cutoff.clone()),
        ]);
        let private = Condition::and(vec![Condition::equals("isPrivate", Value::string("Y")), made]);
        clean_conversations(facade, resources, &cutoff, Some(private), deadline, &mut cleaned)?;
    }
    if retention.conversation_days > 0 && !cleaned.stopped_early {
        let cutoff = stamp(now - i64::from(retention.conversation_days) * DAY);
        clean_conversations(facade, resources, &cutoff, None, deadline, &mut cleaned)?;
    }
    if retention.run_days > 0 && !cleaned.stopped_early {
        let cutoff = stamp(now - i64::from(retention.run_days) * DAY);
        clean_lone_runs(facade, resources, &cutoff, deadline, &mut cleaned)?;
    }
    Ok(cleaned)
}

fn stamp(millis: i64) -> Value {
    moqui_core::user::stamp_value(millis)
}

fn ids(rows: &[moqui_core::entity::EntityValue], field: &str) -> Vec<String> {
    rows.iter().filter_map(|row| text_of(row, field)).collect()
}

fn values(ids: &[String]) -> Vec<Value> {
    ids.iter().map(Value::string).collect()
}

/// The conversations with no message since `cutoff`: of the private ones that `private` finds, whatever cites them and
/// with their workers' too, else of all that nothing cites.
fn clean_conversations(
    facade: &EntityFacade,
    resources: Option<&ResourceFacade>,
    cutoff: &Value,
    private: Option<Condition>,
    deadline: Instant,
    cleaned: &mut Cleaned,
) -> Result<(), Error> {
    let mut after: Option<String> = None;
    loop {
        let mut find = facade
            .find(CONVERSATION)?
            .condition(crate::conversation::native_condition())
            .condition(Condition::or(vec![
                Condition::less("lastMessageDate", cutoff.clone()),
                Condition::and(vec![
                    Condition::is_null("lastMessageDate"),
                    Condition::less("createdDate", cutoff.clone()),
                ]),
            ]))
            .select_field("conversationId")
            .order_by("conversationId", false)
            .limit(PAGE)
            .use_cache(false);
        if let Some(private) = &private {
            find = find.condition(private.clone());
        }
        if let Some(last) = &after {
            find = find.condition(Condition::greater("conversationId", Value::string(last)));
        }
        let page = ids(find.list()?.values(), "conversationId");
        let Some(last) = page.last().cloned() else {
            return Ok(());
        };
        for conversation_id in &page {
            if Instant::now() >= deadline {
                cleaned.stopped_early = true;
                return Ok(());
            }
            let runs = runs_of(facade, conversation_id)?;
            let workers = match &private {
                Some(_) => workers_of(facade, &runs)?,
                None => Vec::new(),
            };
            let mut all = runs.clone();
            all.extend(workers.iter().flat_map(|(_, runs)| runs.iter().cloned()));
            if !all_ended(facade, &all)? || (private.is_none() && cited(facade, &runs)?) {
                continue;
            }
            let mut files = Vec::new();
            let deleted = facade
                .transactions_for(RUN)?
                .run(TransactionAttribute::ForceNew, None, || {
                    if private.is_some() {
                        for entity in CITING {
                            delete_citing(facade, entity, "agentRunId", &all)?;
                        }
                        delete_citing(facade, DATASET_ITEM, "sourceRunId", &all)?;
                    }
                    for (worker, runs) in &workers {
                        delete_conversation(facade, worker, runs, &mut files)?;
                    }
                    delete_conversation(facade, conversation_id, &runs, &mut files)
                });
            match deleted {
                Ok(_) => {
                    cleaned.conversations += 1 + workers.len() as u64;
                    cleaned.runs += all.len() as u64;
                    remove_files(resources, files);
                }
                Err(error) => {
                    cleaned.failed += 1;
                    tracing::error!("the old agent conversation {conversation_id} was not deleted: {error}");
                }
            }
        }
        if (page.len() as i64) < PAGE {
            return Ok(());
        }
        after = Some(last);
    }
}

fn runs_of(facade: &EntityFacade, conversation_id: &str) -> Result<Vec<String>, Error> {
    let rows = facade
        .find(RUN)?
        .eq("conversationId", Value::string(conversation_id))
        .select_field("agentRunId")
        .use_cache(false)
        .list()?;
    Ok(ids(rows.values(), "agentRunId"))
}

/// The conversations of the workers that `runs` called, each with its runs.
fn workers_of(facade: &EntityFacade, runs: &[String]) -> Result<Vec<(String, Vec<String>)>, Error> {
    if runs.is_empty() {
        return Ok(Vec::new());
    }
    let rows = facade
        .find(CONVERSATION)?
        .condition(Condition::is_in("parentRunId", values(runs)))
        .select_field("conversationId")
        .use_cache(false)
        .list()?;
    ids(rows.values(), "conversationId")
        .into_iter()
        .map(|id| runs_of(facade, &id).map(|runs| (id, runs)))
        .collect()
}

fn delete_citing(facade: &EntityFacade, entity: &str, field: &str, runs: &[String]) -> Result<(), Error> {
    if !runs.is_empty() {
        facade
            .find(entity)?
            .condition(Condition::is_in(field, values(runs)))
            .delete_all()?;
    }
    Ok(())
}

/// Delete a conversation with its `runs` and what they wrote; the files go into `files`.
fn delete_conversation(
    facade: &EntityFacade,
    conversation_id: &str,
    runs: &[String],
    files: &mut Vec<String>,
) -> Result<(), Error> {
    delete_runs(facade, runs, Some(conversation_id), files)?;
    delete_messages(facade, conversation_id, files)?;
    facade
        .find(crate::assist::spoken::LINE)?
        .eq("conversationId", Value::string(conversation_id))
        .delete_all()?;
    facade
        .find(crate::approval::grant::GRANT)?
        .eq("conversationId", Value::string(conversation_id))
        .delete_all()?;
    // the tasks it gave, and the one it is of: each holds what a worker said
    facade
        .find(crate::run::tasks::TASK)?
        .condition(Condition::or(vec![
            Condition::equals("parentConversationId", Value::string(conversation_id)),
            Condition::equals("childConversationId", Value::string(conversation_id)),
        ]))
        .delete_all()?;
    forget_audits(facade, conversation_id)?;
    crate::agent_watch::delete_of(facade, conversation_id)?;
    facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .delete_all()?;
    Ok(())
}

/// Delete what the self audits have of a conversation: what they made of it, and that they read it.
fn forget_audits(facade: &EntityFacade, conversation_id: &str) -> Result<(), Error> {
    for entity in [AUDIT_FACET, AUDIT_ITEM] {
        facade
            .find(entity)?
            .eq("conversationId", Value::string(conversation_id))
            .delete_all()?;
    }
    Ok(())
}

/// Clear what analysis and the content log have of a conversation that became private: what a self audit made of it, what an
/// evaluation took of its runs (but its own user's thumbs, which go with it), its lessons that no administrator approved
/// ([`crate::memory::withdraw_lessons`]), and the bodies of its logged calls. One that cannot be cleared is an
/// error, and the conversation is not made private by halves.
///
/// # Errors
///
/// Returns an error when the rows cannot be read or written.
pub(crate) fn forget(facade: &EntityFacade, conversation_id: &str, user_id: &str) -> Result<(), Error> {
    forget_audits(facade, conversation_id)?;
    let own = runs_of(facade, conversation_id)?;
    let workers = workers_of(facade, &own)?;
    let mut conversations = vec![conversation_id.to_string()];
    conversations.extend(workers.iter().map(|(id, _)| id.clone()));
    crate::memory::withdraw_lessons(facade, &conversations)?;
    let mut runs = own;
    runs.extend(workers.into_iter().flat_map(|(_, runs)| runs));
    if runs.is_empty() {
        return Ok(());
    }
    delete_citing(facade, DATASET_ITEM, "sourceRunId", &runs)?;
    let scores = facade
        .find(CITING[1])?
        .condition(Condition::is_in("agentRunId", values(&runs)))
        .use_cache(false)
        .list()?;
    for score in scores.values() {
        if text_of(score, "scoredByUserId").as_deref() != Some(user_id) {
            score.delete(facade)?;
        }
    }
    let rows = facade
        .find(RUN)?
        .condition(Condition::is_in("agentRunId", values(&runs)))
        .use_cache(false)
        .list()?;
    for run in rows.values() {
        let stamp = |field: &str| run.get(field).filter(|value| !value.is_null()).cloned();
        let run_id = text_of(run, "agentRunId").unwrap_or_default();
        let from = stamp("startedDate").or_else(|| stamp("submittedDate"));
        crate::usage::clear_run_content(facade, &run_id, user_id, from, stamp("endedDate"))?;
    }
    Ok(())
}

fn clean_lone_runs(
    facade: &EntityFacade,
    resources: Option<&ResourceFacade>,
    cutoff: &Value,
    deadline: Instant,
    cleaned: &mut Cleaned,
) -> Result<(), Error> {
    let terminal: Vec<Value> = RunState::ALL
        .into_iter()
        .filter(|state| state.is_terminal())
        .map(|state| Value::string(state.status_id()))
        .collect();
    let mut after: Option<String> = None;
    loop {
        let mut find = facade
            .find(RUN)?
            .condition(Condition::is_null("conversationId"))
            .condition(Condition::is_null("externalHarnessId"))
            .condition(Condition::is_in("statusId", terminal.clone()))
            .condition(Condition::less("endedDate", cutoff.clone()))
            .select_field("agentRunId")
            .order_by("agentRunId", false)
            .limit(PAGE)
            .use_cache(false);
        if let Some(last) = &after {
            find = find.condition(Condition::greater("agentRunId", Value::string(last)));
        }
        let page = ids(find.list()?.values(), "agentRunId");
        let Some(last) = page.last().cloned() else {
            return Ok(());
        };
        for run_id in &page {
            if Instant::now() >= deadline {
                cleaned.stopped_early = true;
                return Ok(());
            }
            let run = [run_id.clone()];
            if cited(facade, &run)? {
                continue;
            }
            let mut files = Vec::new();
            let deleted = facade
                .transactions_for(RUN)?
                .run(TransactionAttribute::ForceNew, None, || {
                    delete_runs(facade, &run, None, &mut files)
                });
            match deleted {
                Ok(()) => {
                    cleaned.runs += 1;
                    remove_files(resources, files);
                }
                Err(error) => {
                    cleaned.failed += 1;
                    tracing::error!("the old agent run {run_id} was not deleted: {error}");
                }
            }
        }
        if (page.len() as i64) < PAGE {
            return Ok(());
        }
        after = Some(last);
    }
}

/// Every run of `runs` has ended (none is submitted, working or paused).
fn all_ended(facade: &EntityFacade, runs: &[String]) -> Result<bool, Error> {
    if runs.is_empty() {
        return Ok(true);
    }
    let open = facade
        .find(RUN)?
        .condition(Condition::is_in("agentRunId", values(runs)))
        .use_cache(false)
        .list()?
        .values()
        .iter()
        .any(|row| {
            text_of(row, "statusId")
                .and_then(|status| RunState::from_status_id(&status))
                .is_none_or(|state| !state.is_terminal())
        });
    Ok(!open)
}

/// An evaluation cites one of `runs`.
fn cited(facade: &EntityFacade, runs: &[String]) -> Result<bool, Error> {
    if runs.is_empty() {
        return Ok(false);
    }
    for entity in CITING {
        let count = facade
            .find(entity)?
            .condition(Condition::is_in("agentRunId", values(runs)))
            .use_cache(false)
            .count()?;
        if count > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Delete `runs` and what hangs off them, and the artifacts of `conversation_id`; their files go into `files`.
fn delete_runs(
    facade: &EntityFacade,
    runs: &[String],
    conversation_id: Option<&str>,
    files: &mut Vec<String>,
) -> Result<(), Error> {
    let mut artifact_scope = Vec::new();
    if !runs.is_empty() {
        artifact_scope.push(Condition::is_in("agentRunId", values(runs)));
    }
    if let Some(id) = conversation_id {
        artifact_scope.push(Condition::equals("conversationId", Value::string(id)));
    }
    if !artifact_scope.is_empty() {
        let artifacts = ids(
            facade
                .find(ARTIFACT)?
                .condition(Condition::or(artifact_scope))
                .select_field("agentArtifactId")
                .use_cache(false)
                .list()?
                .values(),
            "agentArtifactId",
        );
        if !artifacts.is_empty() {
            let parts = facade
                .find(ARTIFACT_PART)?
                .condition(Condition::is_in("agentArtifactId", values(&artifacts)));
            files.extend(ids(
                parts
                    .clone()
                    .select_field("fileLocation")
                    .use_cache(false)
                    .list()?
                    .values(),
                "fileLocation",
            ));
            parts.delete_all()?;
            facade
                .find(ARTIFACT)?
                .condition(Condition::is_in("agentArtifactId", values(&artifacts)))
                .delete_all()?;
        }
    }
    if runs.is_empty() {
        return Ok(());
    }
    files.extend(ids(
        facade
            .find(TOOL_CALL)?
            .condition(Condition::is_in("agentRunId", values(runs)))
            .condition(Condition::is_not_null("spillLocation"))
            .select_field("spillLocation")
            .use_cache(false)
            .list()?
            .values(),
        "spillLocation",
    ));
    for entity in RUN_CHILDREN {
        facade
            .find(entity)?
            .condition(Condition::is_in("agentRunId", values(runs)))
            .delete_all()?;
    }
    facade
        .find(RUN)?
        .condition(Condition::is_in("agentRunId", values(runs)))
        .delete_all()?;
    Ok(())
}

/// Delete the messages of `conversation_id` with their parts; the parts' files go into `files`.
fn delete_messages(facade: &EntityFacade, conversation_id: &str, files: &mut Vec<String>) -> Result<(), Error> {
    let messages = ids(
        facade
            .find(MESSAGE)?
            .eq("conversationId", Value::string(conversation_id))
            .select_field("agentMessageId")
            .use_cache(false)
            .list()?
            .values(),
        "agentMessageId",
    );
    for chunk in messages.chunks(500) {
        let parts = facade
            .find(PART)?
            .condition(Condition::is_in("agentMessageId", values(chunk)));
        files.extend(ids(
            parts
                .clone()
                .select_field("fileLocation")
                .use_cache(false)
                .list()?
                .values(),
            "fileLocation",
        ));
        parts.delete_all()?;
        facade
            .find(MESSAGE)?
            .condition(Condition::is_in("agentMessageId", values(chunk)))
            .delete_all()?;
    }
    Ok(())
}

/// Remove the files of what was deleted, each once; one that fails is logged.
pub(crate) fn remove_files(resources: Option<&ResourceFacade>, mut files: Vec<String>) {
    let Some(resources) = resources else {
        return;
    };
    files.sort();
    files.dedup();
    for location in files.iter().filter(|location| !location.is_empty()) {
        if let Err(error) = resources.delete(location) {
            tracing::error!("the file {location} of a deleted agent conversation or run was not removed: {error}");
        }
    }
}
