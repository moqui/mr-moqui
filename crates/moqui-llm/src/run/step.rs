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

//! The step job (plan 4.4): one model call of a run and the tool calls it asks for, in a fresh execution context of
//! the agent pool, logged in as the run's user (`internal_login_user`) with the loop-guard origin set.
//!
//! A step takes the run's lease, folds in the input that came meanwhile (steering), finishes what the last step left:
//! a tool call still waiting runs, a paused one resumes with its input (taken in the transaction that marks it running,
//! the decision on its approval by the approval's id), and one left running by a node that stopped is `UnknownOutcome`
//! (a READ runs again; a write, destructive or external call never does, its begun approval is `UnknownOutcome` too,
//! and the model is told to check its outcome). Then the budget is checked (an interactive run pauses with a "continue?" question, a background one
//! fails `budget_exhausted`), the request is built from the conversation's frozen prefix, its history and the newest
//! message's tail, compacted first when it is over the model's high watermark ([`crate::window`]), and the model is
//! called with no transaction open. A JSON tool mode reply is read as its protocol object, and a native reply's calls
//! written as text are taken as calls ([`crate::json_mode`]). The reply is stored (the step, the assistant
//! message, its tool calls), and the calls run in model order: consecutive READ calls in parallel when the model allows
//! it, the rest one at a time. A call that pauses moves the run to InputRequired or AuthRequired and ends the step; a
//! reply with no calls completes the run; otherwise the next step job is queued.

use std::collections::{BTreeSet, HashMap};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::context::{Approvals, Exhausted, RunLimits, RunRef, ScreenHandle, Spill, ToolCallRef, UserRef};
use super::{
    engine, held, in_cache_tx, in_tx, lease, load_run, model, narrow, now_millis, pool, quietly, stamp, transition,
    AgentDef, Budget, Change, EventSink, Hold, Holder, LocalRun, RunRow, RunState, TurnContext, INPUT, MESSAGE, PART,
    QUESTION, RUN, TOOL_CALL,
};
use crate::images::tokens::{self as image_tokens, ImageRule};
use crate::images::{send, steady};
use crate::prompt::{self, Catalog, PrefixSpec, PromptTexts, PromptVars};
use crate::provider::{
    self, CallOptions, Finish, Message, ModelRequest, ProviderEvent, Recorder, ReplayBag, Role, Signal,
};
use crate::registry::Target;
use crate::tokens::Window;
use crate::tools::{self, caps, AgentTool, Classification, Offered, ToolInput, ToolOutcome, ToolPolicy};
use crate::usage::CallSource;
use crate::window;
use crate::{int_of, text_of};
use moqui_core::context::framework_thread;
use moqui_core::context::{AgentOrigin, ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{fence, is_transaction_conflict, EntityFacade, EntityValue};
use moqui_core::user::withhold::{self, Withheld};

/// A tool result over this many characters is cut when the model gives no `result-cap-chars`.
const DEFAULT_RESULT_CAP: usize = 8000;
/// What a tool call's `resultSummary` keeps.
const SUMMARY_CAP: usize = 4000;
/// What the calls besides a step's own (the intent hint, the summary, the schema repair) spent, until the run's totals
/// and budget take it ([`Turn::settle_side`]).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SideSpend {
    usage: crate::usage::Usage,
    cost: rust_decimal::Decimal,
}

impl SideSpend {
    fn add(&mut self, reply: &provider::Reply) {
        self.usage.add(&reply.usage);
        self.cost += reply.cost.unwrap_or_default();
    }
}

/// The system text of the schema repair call.
const SCHEMA_REPAIR: &str = "You fix the arguments of a tool call so that they fit the tool's JSON schema. Keep the values \
the call meant, convert them to the schema's types, and leave out what has no place in it. Answer with only the arguments \
as one JSON object.";
/// The tool calls of a run on a small model that sets no `max-tool-calls` (plan 7.9). A standard model's follow the run's
/// step cap ([`Budget::turn_tool_calls`]).
pub(crate) const SMALL_TOOL_CALLS: u32 = 12;
/// Independent reads run at most this many at a time, fewer when the connection pool has less room
/// ([`super::Engine::parallel_reads`]).
pub(crate) const PARALLEL_READS: usize = 4;

/// One part of a message to store.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Part {
    pub kind: &'static str,
    pub text: Option<String>,
    pub data: Option<Json>,
    pub tool_call_id: Option<String>,
    pub metadata: Option<Json>,
}

impl Part {
    pub(crate) fn text(text: &str) -> Self {
        Self {
            kind: "AgpkText",
            text: Some(text.to_string()),
            ..Self::default()
        }
    }

    /// A file the user attached: its data `{attachmentId, ref, fileName, mediaType, size, location}`.
    pub(crate) fn file(data: &Json) -> Self {
        Self {
            kind: "AgpkFile",
            data: Some(data.clone()),
            ..Self::default()
        }
    }
}

/// A user message's parts: its text, then a `file` part for each attachment.
pub(crate) fn message_parts(text: &str, attachments: &[Json]) -> Vec<Part> {
    let mut parts = vec![Part::text(text)];
    parts.extend(attachments.iter().map(Part::file));
    parts
}

/// Append a message to the conversation, numbered from its `lastMessageSeq` read for update, in a transaction of its
/// own or the one in place. Out: its id.
#[allow(clippy::too_many_arguments)]
pub(crate) fn append_message(
    facade: &EntityFacade,
    conversation_id: &str,
    run_id: Option<&str>,
    role: &str,
    user_id: Option<&str>,
    client_message_id: Option<&str>,
    parts: &[Part],
    metadata: Option<&Json>,
    replay: Option<&ReplayBag>,
) -> Result<String, Error> {
    append_message_as(
        facade,
        conversation_id,
        run_id,
        role,
        user_id,
        client_message_id,
        parts,
        metadata,
        replay,
        None,
    )
}

/// [`append_message`] of `message`, a value made earlier (its id given out before the reply came), else a new one.
#[allow(clippy::too_many_arguments)]
fn append_message_as(
    facade: &EntityFacade,
    conversation_id: &str,
    run_id: Option<&str>,
    role: &str,
    user_id: Option<&str>,
    client_message_id: Option<&str>,
    parts: &[Part],
    metadata: Option<&Json>,
    replay: Option<&ReplayBag>,
    message: Option<EntityValue>,
) -> Result<String, Error> {
    in_cache_tx(facade, || {
        append_in_tx(
            facade,
            conversation_id,
            run_id,
            role,
            user_id,
            client_message_id,
            parts,
            metadata,
            replay,
            message,
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn append_in_tx(
    facade: &EntityFacade,
    conversation_id: &str,
    run_id: Option<&str>,
    role: &str,
    user_id: Option<&str>,
    client_message_id: Option<&str>,
    parts: &[Part],
    metadata: Option<&Json>,
    replay: Option<&ReplayBag>,
    message: Option<EntityValue>,
) -> Result<String, Error> {
    let Some(mut conversation) = facade
        .find(super::CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .for_update(true)
        .disable_authz()
        .one()?
    else {
        return Err(Error::new(format!("there is no agent conversation {conversation_id}")));
    };
    let seq = int_of(&conversation, "lastMessageSeq").unwrap_or(0) + 1;
    let now = now_millis();
    let mut row = match message {
        Some(row) => row,
        None => {
            let mut row = facade.make_value(MESSAGE)?;
            row.set_sequenced_id_primary(facade)?;
            row
        }
    };
    row.set("conversationId", Value::string(conversation_id));
    row.set("messageSeq", Value::I64(seq));
    row.set("role", Value::string(role));
    row.set("createdDate", stamp(now));
    if let Some(run_id) = run_id {
        row.set("agentRunId", Value::string(run_id));
    }
    if let Some(user_id) = user_id {
        row.set("userId", Value::string(user_id));
    }
    if let Some(client_message_id) = client_message_id {
        row.set("clientMessageId", Value::string(client_message_id));
    }
    if let Some(metadata) = metadata {
        row.set("metadataJson", Value::string(metadata.to_string()));
    }
    if let Some(bag) = replay {
        row.set("replayJson", Value::string(bag.to_json()));
        row.set("replayEndpointId", Value::string(&bag.endpoint_id));
        row.set("replayModelId", Value::string(&bag.model_id));
    }
    row.create(facade)?;
    let message_id = text_of(&row, "agentMessageId").unwrap_or_default();
    for (index, part) in parts.iter().enumerate() {
        let mut part_row = facade.make_value(PART)?;
        part_row.set("agentMessageId", Value::string(&message_id));
        part_row.set("partSeq", Value::I64(i64::try_from(index).unwrap_or(0) + 1));
        part_row.set("partKindEnumId", Value::string(part.kind));
        if let Some(text) = &part.text {
            part_row.set("textValue", Value::string(text));
        }
        if let Some(data) = &part.data {
            let bound;
            let stored = if part.kind == "AgpkFile" && data.get("selection").is_some() {
                bound = crate::assist::documents::bind(facade, conversation_id, data)?;
                &bound
            } else {
                data
            };
            part_row.set("dataJson", Value::string(stored.to_string()));
        }
        if let Some(tool_call_id) = &part.tool_call_id {
            part_row.set("toolCallId", Value::string(tool_call_id));
        }
        if let Some(metadata) = &part.metadata {
            part_row.set("metadataJson", Value::string(metadata.to_string()));
        }
        if part.kind == "AgpkFile" {
            let data = part.data.as_ref();
            for (field, key) in [
                ("fileName", "fileName"),
                ("mediaType", "mediaType"),
                ("fileLocation", "location"),
            ] {
                if let Some(value) = data.and_then(|data| data.get(key)).and_then(Json::as_str) {
                    part_row.set(field, Value::string(value));
                }
            }
        }
        part_row.create(facade)?;
    }
    conversation.set("lastMessageSeq", Value::I64(seq));
    conversation.set("lastMessageDate", stamp(now));
    conversation.update(facade)?;
    Ok(message_id)
}

/// The model of a step ([`model::of_run_kept`]).
fn resolve_target(
    llm: &crate::LlmFacade,
    facade: &EntityFacade,
    agent: &AgentDef,
    run: &RunRow,
) -> Result<(Target, model::Keeps), Error> {
    if !llm.enabled() {
        return Err(Error::new("the llm-facade is disabled"));
    }
    model::of_run_kept(&llm.registry(facade), facade, agent, run)
}

/// Where a call goes again when `reply` says `target`'s endpoint could not be reached ([`provider::ProviderError::unreachable`])
/// and nothing came back of it (no text, no call, no output): [`crate::registry::Registry::unreachable_fallback`]. None
/// for any other reply, so an answer of the model, an error status or a stream cut after it began is never sent twice.
pub(crate) fn unreachable_fallback(
    registry: &crate::registry::Registry,
    target: &Target,
    reply: &provider::Reply,
    local_only: bool,
) -> Option<Target> {
    unreachable(reply)
        .then(|| registry.unreachable_fallback(target, local_only))
        .flatten()
}

/// Whether `reply` says that its endpoint could not be reached, with nothing of an answer before.
fn unreachable(reply: &provider::Reply) -> bool {
    let nothing = reply.text.is_empty() && reply.tool_calls.is_empty() && reply.usage.output == 0;
    nothing && reply.finish.error().is_some_and(provider::ProviderError::unreachable)
}

/// What a worker at its turns is asked in its last step.
const CLOSING_NOTE: &str =
    "You have reached your limit of turns, and no tool is offered now. Answer at once with what you \
                            found so far, each fact with its place, and say what is left to look at.";

/// The last step of a worker at its turns ([`Turn::closing`]) asks for what it found so far, and offers no tool.
fn closed(closing: bool, request: &mut ModelRequest) {
    if closing {
        request.tools.clear();
        request.history.push(Message::user(CLOSING_NOTE));
    }
}

/// The nudge after an empty reply: a worker's last step at its turns ([`closed`]) offers no tool to call.
fn nudge(closing: bool) -> &'static str {
    if closing {
        CLOSING_NOTE
    } else {
        provider::EMPTY_NUDGE
    }
}

/// How long a run keeps to the fallback of an endpoint it found down.
const DOWN_KEEP: Duration = Duration::from_secs(3600);

/// The endpoints runs found down (plans/archive/Chat-Mesh.md §4.5), by run: for the rest of the run a step whose model is on one
/// of them goes to its fallback at once (following a fallback found down too), so it waits out no connect timeout again,
/// and its window is the fallback model's. Each endpoint a run found down is kept, so a later failure of the fallback
/// does not send the run back to the first. Kept in memory for [`DOWN_KEEP`]; a run taken up on another node tries the
/// endpoints again.
#[derive(Default)]
pub(crate) struct DownEndpoints {
    runs: std::sync::Mutex<HashMap<String, RunDown>>,
}

/// What one run found down: when it last did, and each endpoint with the fallback it went to.
struct RunDown {
    at: Instant,
    found: Vec<(String, Target)>,
}

impl DownEndpoints {
    /// `run_id` found `down` (an endpoint id) unreachable and went to `fallback`; what it found before stays.
    pub(crate) fn remember(&self, run_id: &str, down: &str, fallback: &Target) {
        let mut runs = moqui_lib::sync::lock(&self.runs);
        runs.retain(|_, run| run.at.elapsed() < DOWN_KEEP);
        let run = runs.entry(run_id.to_string()).or_insert_with(|| RunDown {
            at: Instant::now(),
            found: Vec::new(),
        });
        run.at = Instant::now();
        if let Some(kept) = run.found.iter_mut().find(|(endpoint, _)| endpoint == down) {
            kept.1 = fallback.clone();
        } else {
            run.found.push((down.to_string(), fallback.clone()));
        }
    }

    /// Where `run_id` goes for `target`: the fallback of its endpoint when the run found that down, and on along the
    /// fallbacks found down; None when `target`'s endpoint is not one of them, or the fallback is not local and the
    /// run's calls are to be now (`local_only`). It stands in for what `target` is now, not for what it was then.
    pub(crate) fn recall(&self, run_id: &str, target: &Target, local_only: bool) -> Option<Target> {
        let runs = moqui_lib::sync::lock(&self.runs);
        let RunDown { at, found } = runs.get(run_id)?;
        if at.elapsed() >= DOWN_KEEP {
            return None;
        }
        let next = |endpoint: &str| {
            found
                .iter()
                .find(|(down, _)| down == endpoint)
                .map(|(_, fallback)| fallback)
        };
        let mut current = next(&target.endpoint.id)?;
        // at most once round every endpoint found down, so a loop of fallbacks ends
        for _ in 0..found.len() {
            match next(&current.endpoint.id) {
                Some(further) if further.endpoint.id != target.endpoint.id => current = further,
                _ => break,
            }
        }
        if local_only && !current.endpoint.local {
            return None;
        }
        let mut found = current.clone();
        let first = target.fell_back_from.as_ref().unwrap_or(&target.model.id);
        found.fell_back_from = Some(first.clone()).filter(|first| *first != found.model.id);
        Some(found)
    }
}

fn down_endpoints(factory: &ExecutionContextFactory) -> Arc<DownEndpoints> {
    factory.extension(|_| DownEndpoints::default())
}

/// Where the calls of `run_id` go in place of `target`, whose endpoint this node's steps of it found down.
pub(super) fn fallen_back(
    factory: &ExecutionContextFactory,
    run_id: &str,
    target: &Target,
    local_only: bool,
) -> Option<Target> {
    down_endpoints(factory).recall(run_id, target, local_only)
}

/// Input for a run not taken yet.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OpenInput {
    pub input_id: String,
    /// The `AgentInputKind` `enumCode`.
    pub kind: String,
    pub text: String,
    pub data: Option<Json>,
    /// The client's own id of a message, which the folded message keeps.
    pub client_message_id: Option<String>,
}

impl OpenInput {
    fn tool_input(&self) -> ToolInput {
        ToolInput {
            kind: self.kind.clone(),
            text: self.text.clone(),
            data: self.data.clone(),
        }
    }

    fn tail(&self) -> Option<String> {
        self.data
            .as_ref()
            .and_then(|data| data.get("tail"))
            .and_then(Json::as_str)
            .map(str::to_string)
    }
}

/// Whether `run` is narrowed further than the step loaded it (a message or an answer from a narrowed context marked it
/// meanwhile, [`super::narrow::narrow_by_input`]), with such input open: the step must not fold it in un-narrowed.
///
/// # Errors
///
/// Returns an error when the run cannot be read.
pub(crate) fn narrowed_since(facade: &EntityFacade, run: &RunRow, inputs: &[OpenInput]) -> Result<bool, Error> {
    if !inputs
        .iter()
        .any(|input| matches!(input.kind.as_str(), "message" | "answer" | "decision"))
    {
        return Ok(false);
    }
    Ok(load_run(facade, &run.run_id)?.is_some_and(|now| {
        now.narrow_scope != run.narrow_scope || (run.narrow_user_id.is_none() && now.narrow_user_id.is_some())
    }))
}

/// The run's input not taken yet, oldest first.
pub(crate) fn open_inputs(facade: &EntityFacade, run_id: &str) -> Result<Vec<OpenInput>, Error> {
    let rows = facade
        .find(INPUT)?
        .eq("agentRunId", Value::string(run_id))
        .condition(Condition::is_null("consumedDate"))
        .order_by("receivedDate", false)
        .order_by("inputId", false)
        .disable_authz()
        .list()?;
    Ok(rows
        .values()
        .iter()
        .map(|row| OpenInput {
            input_id: text_of(row, "inputId").unwrap_or_default(),
            kind: match text_of(row, "inputKindEnumId").as_deref() {
                Some("AgikAnswer") => "answer",
                Some("AgikDecision") => "decision",
                Some("AgikRemote") => "remote",
                Some("AgikWait") => "wait",
                Some("AgikTask") => "task",
                _ => "message",
            }
            .to_string(),
            text: text_of(row, "messageText").unwrap_or_default(),
            data: text_of(row, "dataJson").and_then(|text| serde_json::from_str(&text).ok()),
            client_message_id: text_of(row, "clientMessageId"),
        })
        .collect())
}

/// An open message input read again for update: its text as it is now, or none when it was taken meanwhile (a
/// queued message the user canceled is taken without being folded in).
fn locked_input(facade: &EntityFacade, input: &OpenInput) -> Result<Option<OpenInput>, Error> {
    let row = facade
        .find(INPUT)?
        .eq("inputId", Value::string(&input.input_id))
        .for_update(true)
        .disable_authz()
        .one()?;
    Ok(row
        .filter(|row| row.get("consumedDate").is_none_or(moqui_lib::object::is_empty))
        .map(|row| OpenInput {
            text: text_of(&row, "messageText").unwrap_or_default(),
            ..input.clone()
        }))
}

pub(crate) fn consume_input(facade: &EntityFacade, input_id: &str) -> Result<(), Error> {
    in_tx(facade, || {
        facade
            .find(INPUT)?
            .eq("inputId", Value::string(input_id))
            .disable_authz()
            .update_all([("consumedDate".to_string(), stamp(now_millis()))])
            .map(|_| ())
    })
}

pub(crate) fn answer_question(facade: &EntityFacade, question_id: &str, answer: &Json) -> Result<(), Error> {
    in_tx(facade, || {
        facade
            .find(QUESTION)?
            .eq("questionId", Value::string(question_id))
            .eq("statusId", Value::string("AgqOpen"))
            .for_update(true)
            .disable_authz()
            .update_all([
                ("statusId".to_string(), Value::string("AgqAnswered")),
                ("answerJson".to_string(), Value::string(answer.to_string())),
                ("answeredDate".to_string(), stamp(now_millis())),
            ])
            .map(|_| ())
    })
}

/// A tool call of the run's last assistant message, as stored.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StoredCall {
    pub tool_call_id: String,
    pub provider_id: String,
    pub name: String,
    pub arguments: Json,
    pub status: String,
    pub classification: Option<Classification>,
}

impl StoredCall {
    fn is_open(&self) -> bool {
        matches!(
            self.status.as_str(),
            "AgtcPending" | "AgtcRunning" | "AgtcAwaiting" | "AgtcUnknownOutcome"
        )
    }

    fn reference(&self) -> ToolCallRef {
        ToolCallRef {
            tool_call_id: self.tool_call_id.clone(),
            provider_call_id: self.provider_id.clone(),
            name: self.name.clone(),
            classification: self.classification.unwrap_or_default(),
        }
    }
}

/// The tool calls of the run's newest assistant message, in model order.
fn last_calls(facade: &EntityFacade, run_id: &str) -> Result<Vec<StoredCall>, Error> {
    let Some(message) = facade
        .find(MESSAGE)?
        .eq("agentRunId", Value::string(run_id))
        .eq("role", Value::string("assistant"))
        .order_by("messageSeq", true)
        .limit(1)
        .disable_authz()
        .list()?
        .into_values()
        .into_iter()
        .next()
    else {
        return Ok(Vec::new());
    };
    let message_id = text_of(&message, "agentMessageId").unwrap_or_default();
    let parts = facade
        .find(PART)?
        .eq("agentMessageId", Value::string(&message_id))
        .eq("partKindEnumId", Value::string("AgpkToolCall"))
        .order_by("partSeq", false)
        .disable_authz()
        .list()?;
    let ids: Vec<String> = parts
        .values()
        .iter()
        .filter_map(|part| text_of(part, "toolCallId"))
        .collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = facade
        .find(TOOL_CALL)?
        .condition(Condition::is_in("toolCallId", ids.iter().map(Value::string).collect()))
        .disable_authz()
        .list()?;
    let by_id: HashMap<String, &EntityValue> = rows
        .values()
        .iter()
        .filter_map(|row| text_of(row, "toolCallId").map(|id| (id, row)))
        .collect();
    Ok(ids
        .iter()
        .filter_map(|id| by_id.get(id))
        .map(|row| StoredCall {
            tool_call_id: text_of(row, "toolCallId").unwrap_or_default(),
            provider_id: text_of(row, "providerCallId").unwrap_or_default(),
            name: text_of(row, "toolName").unwrap_or_default(),
            arguments: text_of(row, "argumentsJson")
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_else(|| json!({})),
            status: text_of(row, "statusId").unwrap_or_default(),
            classification: text_of(row, "classificationEnumId").and_then(|class| Classification::parse(&class)),
        })
        .collect())
}

/// The failure of a tool that panicked ([`invoke`]).
const TOOL_PANICKED: &str = "the tool failed unexpectedly";

/// What the model reads of a call that may or may not have taken effect.
fn unknown_outcome_text(name: &str, why: &str) -> String {
    format!("The outcome of this {name} call is unknown: {why}. Check whether it took effect before you call it again.")
}

/// The input a paused call resumes with (HL-040): the decision on its approval, picked by the approval's id; else an
/// answer or a remote agent's reply (a question, a remote task, a delegated call past its approval); else, for a call
/// with no approval, a message, which answers a question. A call with an approval never takes a message, so a message
/// queued meanwhile reaches the conversation.
fn resume_input(inputs: &[OpenInput], approval: Option<&crate::approval::ApprovalView>) -> Option<usize> {
    let decision_on = |input: &OpenInput, approval_id: &str| {
        input.kind == "decision"
            && input
                .data
                .as_ref()
                .and_then(|data| data.get("approvalId"))
                .and_then(Json::as_str)
                == Some(approval_id)
    };
    // the end of a long wait first, which nothing else is (a worker's end may be open beside it)
    let waited = inputs.iter().position(|input| input.kind == "wait");
    waited
        .or_else(|| approval.and_then(|view| inputs.iter().position(|input| decision_on(input, &view.approval_id))))
        .or_else(|| {
            inputs
                .iter()
                .position(|input| matches!(input.kind.as_str(), "answer" | "remote"))
        })
        .or_else(|| {
            approval
                .is_none()
                .then(|| inputs.iter().position(|input| input.kind == "message"))
                .flatten()
        })
}

/// Close the tool calls a run that ended left open, so the conversation's history has a result for every call: one
/// still pending or waiting did not run; one left running (a write resumed or begun when the step stopped, panicked
/// or was canceled) may have taken effect and is an unknown outcome (HL-040). A call whose result is stored already is
/// left as it is.
pub(crate) fn close_open_calls(facade: &EntityFacade, run_id: &str, sink: &mut EventSink) -> Result<(), Error> {
    close_open_calls_with(facade, run_id, sink, "Not run: the run ended before this call.")
}

/// [`close_open_calls`], with what the model reads of a call that did not run.
pub(crate) fn close_open_calls_with(
    facade: &EntityFacade,
    run_id: &str,
    sink: &mut EventSink,
    not_run: &str,
) -> Result<(), Error> {
    let Some(run) = load_run(facade, run_id)? else {
        return Ok(());
    };
    for call in last_calls(facade, run_id)?.into_iter().filter(StoredCall::is_open) {
        let (text, status) = match call.status.as_str() {
            "AgtcRunning" | "AgtcUnknownOutcome" => {
                if has_result(facade, &call.tool_call_id)? {
                    continue;
                }
                (
                    unknown_outcome_text(&call.name, "the run ended while it ran"),
                    "AgtcUnknownOutcome",
                )
            }
            _ => (not_run.to_string(), "AgtcFailed"),
        };
        // in the transition's own transaction, which gave the lease up
        store_result(facade, &run, &call, &text, true, status, sink, Hold::LeaseOrNone)?;
    }
    Ok(())
}

/// The call a paused run waits in ([`super::waits`]): its id, tool and arguments.
pub(super) fn waiting_call(facade: &EntityFacade, run_id: &str) -> Result<Option<(String, String, Json)>, Error> {
    Ok(last_calls(facade, run_id)?
        .into_iter()
        .find(|call| call.status == "AgtcAwaiting")
        .map(|call| (call.tool_call_id, call.name, call.arguments)))
}

/// Close the call a run that ended was waiting in: it ran, and what it waited on goes on without the run.
pub(super) fn close_waiting_call(
    facade: &EntityFacade,
    run: &RunRow,
    kind: tools::PauseKind,
    sink: &mut EventSink,
) -> Result<(), Error> {
    let Some(call) = last_calls(facade, &run.run_id)?
        .into_iter()
        .find(|call| call.status == "AgtcAwaiting")
    else {
        return Ok(());
    };
    let (text, brief) = if kind == tools::PauseKind::Worker {
        (
            "The run ended while it waited for its tasks, so their workers were stopped.",
            "stopped",
        )
    } else if kind == tools::PauseKind::Watch {
        (
            "The run ended while it waited for a change. What it watches is watched on.",
            "stopped",
        )
    } else {
        (
            "The run ended while it waited. What it waited on may still be running: a command goes on in its terminal \
             until it ends or the user stops it there. Look before you start it again.",
            "left running",
        )
    };
    store_result_with(
        facade,
        run,
        &call,
        text,
        Some(brief),
        &[],
        true,
        "AgtcFailed",
        sink,
        Hold::LeaseOrNone,
        None,
        None,
    )
}

/// Whether the call's result is stored (a tool message names it).
fn has_result(facade: &EntityFacade, tool_call_id: &str) -> Result<bool, Error> {
    Ok(facade
        .find(PART)?
        .eq("toolCallId", Value::string(tool_call_id))
        .eq("partKindEnumId", Value::string("AgpkToolResult"))
        .disable_authz()
        .count()?
        > 0)
}

/// `object` with `key` when there is a text for it.
fn with_text(mut object: Json, key: &str, text: Option<&str>) -> Json {
    if let Some(text) = text {
        object[key] = json!(text);
    }
    object
}

/// Store a tool call's result: its row's status and summary, and the tool message the model reads; only while `hold`
/// allows this node to write the run.
#[allow(clippy::too_many_arguments)]
fn store_result(
    facade: &EntityFacade,
    run: &RunRow,
    call: &StoredCall,
    text: &str,
    is_error: bool,
    status_id: &str,
    sink: &mut EventSink,
    hold: Hold,
) -> Result<(), Error> {
    store_result_with(
        facade,
        run,
        call,
        text,
        None,
        &[],
        is_error,
        status_id,
        sink,
        hold,
        None,
        None,
    )
}

/// [`store_result`] with the short result the clients show (`brief`), its stored images, and the artifact of a spilled
/// result, written in the same transaction under the lease check; an artifact whose result is not stored is removed. `told`
/// is the mark of the screen's tools the text ends with ([`super::screen_note`]).
#[allow(clippy::too_many_arguments)]
fn store_result_with(
    facade: &EntityFacade,
    run: &RunRow,
    call: &StoredCall,
    text: &str,
    brief: Option<&str>,
    images: &[crate::images::ImageRef],
    is_error: bool,
    status_id: &str,
    sink: &mut EventSink,
    hold: Hold,
    artifact: Option<&tools::spill::Artifact>,
    told: Option<&Json>,
) -> Result<(), Error> {
    let holder = sink.holder().clone();
    let mut metadata = with_text(
        json!({"providerCallId": call.provider_id, "name": call.name, "isError": is_error}),
        "brief",
        brief,
    );
    if let Some(mark) = told {
        metadata[super::screen_note::TOOLS] = mark.clone();
    }
    // the artifact is a resource of the run's factory
    let factory = match artifact {
        Some(_) => Some(sink.factory().ok_or_else(|| Error::new("the server is stopping"))?),
        None => None,
    };
    let stored = in_cache_tx(facade, || {
        held(facade, &run.run_id, &holder, hold)?;
        if let (Some(artifact), Some(factory)) = (artifact, &factory) {
            artifact.write(factory.resource(), facade)?;
        }
        facade
            .find(TOOL_CALL)?
            .eq("toolCallId", Value::string(&call.tool_call_id))
            .for_update(true)
            .disable_authz()
            .update_all([
                ("statusId".to_string(), Value::string(status_id)),
                ("endedDate".to_string(), stamp(now_millis())),
                (
                    "resultSummary".to_string(),
                    Value::string(text.chars().take(SUMMARY_CAP).collect::<String>()),
                ),
            ])?;
        append_message(
            facade,
            &run.conversation_id,
            Some(&run.run_id),
            "tool",
            None,
            None,
            &[Part {
                kind: "AgpkToolResult",
                text: Some(text.to_string()),
                data: crate::images::result_data(images),
                tool_call_id: Some(call.tool_call_id.clone()),
                metadata: Some(metadata),
            }],
            None,
            None,
        )?;
        Ok(())
    });
    if let Err(error) = stored {
        if let (Some(artifact), Some(factory)) = (artifact, &factory) {
            artifact.remove(factory.resource());
        }
        return Err(error);
    }
    let status = match status_id {
        "AgtcDone" => "done",
        "AgtcUnknownOutcome" => "unknown-outcome",
        "AgtcDenied" => "denied",
        _ => "failed",
    };
    let mut payload = json!({"toolCallId": call.tool_call_id, "name": call.name, "status": status, "isError": is_error,
        "text": text.chars().take(2000).collect::<String>()});
    if !images.is_empty() {
        payload["images"] = crate::assist::pictures::shown(images);
    }
    sink.emit("tool.result", with_text(payload, "brief", brief));
    Ok(())
}

/// Set a tool call's status, while this node holds the run's lease.
fn set_call_status(
    facade: &EntityFacade,
    run_id: &str,
    holder: &Holder,
    tool_call_id: &str,
    status_id: &str,
) -> Result<(), Error> {
    in_cache_tx(facade, || {
        held(facade, run_id, holder, Hold::Lease)?;
        let mut fields = vec![("statusId".to_string(), Value::string(status_id))];
        if status_id == "AgtcRunning" {
            fields.push(("startedDate".to_string(), stamp(now_millis())));
        }
        facade
            .find(TOOL_CALL)?
            .eq("toolCallId", Value::string(tool_call_id))
            .for_update(true)
            .disable_authz()
            .update_all(fields)
            .map(|_| ())
    })
}

/// The conversation's history as the model reads it, and the tail of its newest user message: messages in order,
/// compacted ones left out and what compaction did in place ([`crate::window`]); an older user message keeps the
/// tail it was sent with, as text, so the bytes sent before are sent again (append-only).
#[cfg(test)]
pub(crate) fn load_history(
    facade: &EntityFacade,
    conversation_id: &str,
) -> Result<(Vec<Message>, Option<String>), Error> {
    Ok(window::load(facade, conversation_id)?.messages())
}

enum Next {
    /// Queue the next step.
    Continue,
    /// The run paused, ended, or is not this node's to work.
    Stop,
}

/// The pool job of one step. It never fails: an error ends the run Failed, logged.
pub(crate) fn run_step(factory: &Arc<ExecutionContextFactory>, run_id: &str) {
    let engine = engine(factory);
    let local = engine.local(run_id);
    if local.busy.swap(true, Ordering::SeqCst) {
        return;
    }
    let outcome = catch_unwind(AssertUnwindSafe(|| step(factory, run_id, &local)));
    local.busy.store(false, Ordering::SeqCst);
    let lost = local.is_lost() || matches!(&outcome, Ok(Err(error)) if super::is_lease_lost(error));
    if lost {
        // another node took the run over: this one writes nothing more and leaves its state to that node
        tracing::info!("agent run {run_id} went to another node, so this node stopped working it");
        engine.forget_if(run_id, &local);
        return;
    }
    let failure = match outcome {
        Ok(Ok(Next::Continue)) => {
            if let Err(error) = pool::submit(factory, run_id) {
                tracing::error!(
                    "the next step of agent run {run_id} could not be queued, so the recovery sweep will: {error}"
                );
                if let Some(facade) = factory.entity() {
                    if let Err(error) =
                        quietly(|| lease::release_generation(&facade, run_id, engine.node(), local.generation()))
                    {
                        tracing::error!("the lease of agent run {run_id} could not be given up: {error}");
                    }
                }
                engine.forget_if(run_id, &local);
            }
            return;
        }
        Ok(Ok(Next::Stop)) => return,
        // the database ended a transaction of the step for another's, again and again: nothing failed but that, so the
        // run keeps its state and its lease lapses, and the recovery sweep takes it over and counts the attempt
        Ok(Err(error)) if is_transaction_conflict(&error) => {
            tracing::error!("a step of agent run {run_id} was given up, so the recovery sweep takes it over: {error}");
            engine.forget_if(run_id, &local);
            return;
        }
        Ok(Err(error)) => error.to_string(),
        Err(_) => "the step panicked".to_string(),
    };
    tracing::error!("agent run {run_id} failed: {failure}");
    // the error's own text (a database error, a row that does not read) is the log's: the user, the run's events and
    // a chat room the run answers in get a fixed text with the run's id (SEC-AI-91)
    let failure = step_failure_text(run_id);
    if let Some(facade) = factory.entity() {
        let user_id = quietly(|| load_run(&facade, run_id))
            .ok()
            .flatten()
            .map(|run| run.user_id)
            .unwrap_or_default();
        let mut sink = EventSink::new(factory, &facade, run_id, &user_id);
        sink.emit("error", json!({"code": "step_failed", "message": failure}));
        let ended = quietly(|| {
            transition(
                &facade,
                &mut sink,
                run_id,
                RunState::Failed,
                &Change::failed("step_failed", &failure),
            )
        });
        if let Err(error) = ended {
            tracing::error!("agent run {run_id} could not be marked failed: {error}");
        }
    }
    engine.forget_if(run_id, &local);
}

/// What a run whose model declined says: its provider's category and words for it, where it gives them.
fn declined_text(why: Option<&provider::Declined>) -> String {
    let category = why.and_then(|why| why.category.as_deref());
    let mut text = match category {
        Some(category) => format!("the model declined (category {})", prompt::one_line(category, 40)),
        None => "the model declined".to_string(),
    };
    if let Some(explanation) = why.and_then(|why| why.explanation.as_deref()) {
        text.push_str(&format!(": {}", prompt::one_line(explanation, 400)));
    }
    text
}

/// What a run that failed in a step for an error of its own says to its user: a fixed text with the run's id, never the
/// error's text, which the server log holds (SEC-AI-91).
pub(crate) fn step_failure_text(run_id: &str) -> String {
    format!("the step failed; see the server log for agent run {run_id}")
}

/// The working state of one step.
struct Turn {
    factory: Arc<ExecutionContextFactory>,
    facade: EntityFacade,
    run: RunRow,
    run_ref: RunRef,
    user: UserRef,
    agent: AgentDef,
    offered: Vec<Offered>,
    /// The tools the conversation's list leaves out: those the user had turned off when it started
    /// (`AgentConversation.toolsWithheld`).
    tools_off: BTreeSet<String>,
    /// What the user turned off for agents, on a drawer or terminal run: set on the step's session, and on the contexts
    /// of its parallel reads.
    withheld: Option<Arc<Withheld>>,
    /// The agent's tool policy, for what it says of a tool's writes.
    policy: ToolPolicy,
    /// The mode it works in, read again before each round of calls ([`crate::approval::mode`]).
    mode: crate::approval::mode::Mode,
    budget: Budget,
    sink: EventSink,
    local: Arc<LocalRun>,
    result_cap: usize,
    /// The model's `list-limit`; 0 is the list tools' default.
    list_limit: usize,
    /// Reads run at most this many at a time (1 is one at a time).
    parallel: usize,
    per_tool: HashMap<String, u32>,
    /// The conversation's screen session, when the run has the `screen` capability.
    screen: Option<ScreenHandle>,
    /// The step's model, for the calls besides the turn's own (the schema repair).
    target: Option<Target>,
    /// Its calls keep to endpoints marked local, by its agent's rule or its manager's.
    local_only: bool,
    /// It does only while a local model can take them, as its conversation is private.
    by_private: bool,
    /// The tool calls a run on this model may make: its `max-tool-calls`, else 12 for the small variant and 30.
    model_tool_calls: u32,
    /// What the side calls spent and the run's totals do not have yet.
    side: std::sync::Mutex<SideSpend>,
    /// A worker at its turns: this step is its last, with no tools, for what it found so far, and then the run fails with
    /// this text.
    closing: Option<String>,
}

fn step(factory: &Arc<ExecutionContextFactory>, run_id: &str, local: &Arc<LocalRun>) -> Result<Next, Error> {
    let engine = engine(factory);
    let facade = super::facade_of(factory)?;
    let Some(run) = quietly(|| load_run(&facade, run_id))? else {
        engine.forget_if(run_id, local);
        return Ok(Next::Stop);
    };
    if run.state.is_terminal() || run.state.is_paused() {
        engine.forget_if(run_id, local);
        return Ok(Next::Stop);
    }
    let claimed = quietly(|| lease::claim_generation(&facade, run_id, engine.node(), lease::lease_millis(factory)))?;
    let Some(generation) = claimed else {
        tracing::info!("agent run {run_id} is held by another node, so this node leaves it");
        engine.forget_if(run_id, local);
        return Ok(Next::Stop);
    };
    // the step writes at the generation of this claim: once the run is claimed again, by another node or by a resume
    // here, its writes are refused (HL-042)
    local.set_generation(generation);
    let mut sink = EventSink::new(factory, &facade, run_id, &run.user_id);
    sink.hold_at(Some(generation));
    if run.cancel_requested || local.cancel.is_canceled() {
        quietly(|| {
            transition(
                &facade,
                &mut sink,
                run_id,
                RunState::Canceled,
                &Change::reason("canceled"),
            )
        })?;
        engine.forget_if(run_id, local);
        return Ok(Next::Stop);
    }
    // an MCP call's run is driven by the MCP server, never by the pool: one taken over after its node stopped ends
    if run.surface == crate::prompt::Surface::Mcp {
        return fail(
            &facade,
            &mut sink,
            run_id,
            "mcp_interrupted",
            "the MCP call was interrupted; the client may call the tool again",
        );
    }
    let user = quietly(|| user_ref(&facade, run.acting_user()))?;
    login(&user)?;
    // what the user turned off for agents narrows every check of a drawer or terminal run; the others keep the user's
    // full authority (plans: assist agent security granularity, phase 2)
    let withheld = narrow::for_run(&run)?;
    // a run a line over a mesh started runs marked, so its tools are refused what the command line is
    // (plans/archive/Chat-Mesh.md §4.6)
    let mesh_session = quietly(|| moqui_core::service::mesh_admin::run_mark(&facade, run_id));
    ExecutionContext::with_current(|ec| {
        ec.set_agent_origin(Some(AgentOrigin {
            mesh_session,
            floor_scope: run.narrow_scope.clone(),
            agent_id: run.agent_id.clone(),
            run_id: Some(run_id.to_string()),
            withheld: withheld.clone(),
        }));
    });
    let Some(agent) = quietly(|| AgentDef::load(&facade, &run.agent_id))? else {
        return fail(
            &facade,
            &mut sink,
            run_id,
            "no_agent",
            &format!("there is no agent {}", run.agent_id),
        );
    };
    if let Some((code, text)) = lost_standing(&facade, &run, &agent) {
        return fail(&facade, &mut sink, run_id, code, &text);
    }
    if run.state == RunState::Submitted {
        quietly(|| transition(&facade, &mut sink, run_id, RunState::Working, &Change::default()))?;
    }
    let llm = crate::facade(factory);
    let (target, keeps) = match resolve_target(&llm, &facade, &agent, &run) {
        Ok(found) => found,
        Err(error) => return fail(&facade, &mut sink, run_id, "no_model", &error.to_string()),
    };
    let local_only = keeps.is_local();
    let variant = target.model.behavior.prompt_variant;
    let policy = quietly(|| ToolPolicy::load(&facade, &agent.agent_id))?;
    // the tools turned off when the conversation started stay out of its list, so the list never changes; one turned
    // off since is refused when called (`tool_off`)
    let tools_off = match quietly(|| prompt::frozen_tools_withheld(&facade, &run.conversation_id))? {
        Some(snapshot) => snapshot,
        None => withheld.as_ref().map(|held| held.tools.clone()).unwrap_or_default(),
    };
    let own = if run.caps.has(caps::WORKERS) {
        tools::tasks::of_agent(&facade, &agent, &policy, local_only)
    } else {
        Vec::new()
    };
    let offered = tools::without(
        tools::offered(&run.caps, variant, &policy, &agent.role_groups(), &own),
        &tools_off,
    );
    // one that keeps to local models under a manager elsewhere writes nothing and calls no other system
    // ([`super::wall`])
    let offered = if local_only && super::wall::of_run(factory, &facade, &run) == super::wall::Wall::Shut {
        offered
            .into_iter()
            .filter(|offered| offered.tool.spec().classification.is_read() && !offered.tool.spec().goes_out)
            .collect()
    } else {
        offered
    };
    let per_tool = quietly(|| tool_counts(&facade, run_id))?;
    let mode = quietly(|| crate::approval::mode::of_run(&facade, &run))?;
    if mode == crate::approval::mode::Mode::Auto {
        crate::approval::auto::ready::begin(factory, &facade, &llm.registry(&facade), &run, &agent, &target);
    }
    let mut bounded = run.parent_run_id.is_some();
    let (mut aside_tokens, mut aside_cost) = Default::default();
    if run.caps.has(caps::WORKERS) {
        (aside_tokens, aside_cost) = quietly(|| super::tasks::aside(&facade, run_id))?;
        bounded |= quietly(|| super::tasks::any_open(&facade, run_id))?;
    }
    let budget = Budget {
        bounded,
        aside_tokens,
        aside_cost,
        caps: run.limits.clone(),
        steps: run.step_count,
        tool_calls: run.tool_call_count,
        tokens: run.input_tokens + run.output_tokens,
        cost: run.cost,
        active_ms: run.active_seconds * 1000,
        ..Budget::default()
    };
    let screen = (run.caps.has(caps::SCREEN) && crate::screen::installed())
        .then(|| ScreenHandle::new(&run.conversation_id).sized(target.model.behavior.screen_size));
    // a model's own max-tool-calls, else a small model's 12, is a cap the model is told to answer within; a standard
    // model's calls follow the run's step cap, at which an interactive run asks the user to go on as at its steps
    let follows_steps = target.model.behavior.max_tool_calls.is_none()
        && variant == crate::conf::PromptVariant::Standard
        && budget.caps.max_tool_calls.is_none();
    let model_tool_calls = target.model.behavior.max_tool_calls.unwrap_or(match variant {
        crate::conf::PromptVariant::Small => SMALL_TOOL_CALLS,
        crate::conf::PromptVariant::Standard => budget.caps.max_steps.unwrap_or(u32::MAX),
    });
    let mut budget = budget;
    if follows_steps && run.caps.interactive() {
        budget.turn_tool_calls = budget.caps.max_steps;
    }
    let mut turn = Turn {
        screen,
        factory: Arc::clone(factory),
        facade: facade.clone(),
        run_ref: RunRef {
            run_id: run_id.to_string(),
            conversation_id: run.conversation_id.clone(),
            step_seq: i64::from(run.step_count) + 1,
        },
        run,
        user,
        agent,
        offered,
        tools_off,
        withheld,
        policy,
        mode,
        budget,
        sink,
        local: Arc::clone(local),
        result_cap: target
            .model
            .behavior
            .result_cap_chars
            .and_then(|cap| usize::try_from(cap).ok())
            .unwrap_or(DEFAULT_RESULT_CAP),
        list_limit: target
            .model
            .behavior
            .list_limit
            .and_then(|limit| usize::try_from(limit).ok())
            .unwrap_or(0),
        parallel: if target.model.behavior.parallel_tool_calls == Some(false) {
            1
        } else {
            engine.parallel_reads()
        },
        per_tool,
        target: Some(target.clone()),
        local_only,
        by_private: keeps == model::Keeps::Private,
        model_tool_calls,
        side: std::sync::Mutex::new(SideSpend::default()),
        closing: None,
    };
    let started = Instant::now();
    let next = turn.work(&target, started);
    if local.is_lost() {
        turn.sink.discard();
        return next;
    }
    let elapsed = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
    let holder = turn.sink.holder().clone();
    if let Err(error) = quietly(|| add_active_time(&facade, run_id, &holder, elapsed)) {
        tracing::error!("the working time of agent run {run_id} could not be stored: {error}");
    }
    turn.sink.flush_logged();
    next
}

/// The record references the conversation's tool results, user messages and workers' answers hold (plan 7.7).
pub(crate) fn seen_references(facade: &EntityFacade, conversation_id: &str) -> Result<tools::format::Seen, Error> {
    // the active window only, as the model reads it (HL-013): its summary stands for the compacted turns
    let conversation = facade
        .find(super::CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .disable_authz()
        .one()?;
    let through = conversation.as_ref().and_then(|row| int_of(row, "compactedThroughSeq"));
    let mut seen = tools::format::Seen::default();
    if let Some(summary) = conversation.as_ref().and_then(|row| text_of(row, "compactionSummary")) {
        seen.add(&summary);
    }
    let messages = facade
        .find(MESSAGE)?
        .condition(window::active_messages(conversation_id, through))
        .condition(Condition::is_in(
            "role",
            vec![
                Value::string("tool"),
                Value::string("user"),
                // what a worker left
                Value::string(super::mode_note::ROLE),
            ],
        ))
        .disable_authz()
        .list()?;
    let ids: Vec<Value> = messages
        .values()
        .iter()
        .filter_map(|row| text_of(row, "agentMessageId"))
        .map(Value::string)
        .collect();
    if ids.is_empty() {
        return Ok(seen);
    }
    let parts = facade
        .find(PART)?
        .condition(Condition::is_in("agentMessageId", ids))
        .disable_authz()
        .list()?;
    for part in parts.values() {
        if let Some(text) = text_of(part, "textValue") {
            seen.add(&text);
        }
    }
    Ok(seen)
}

/// Whether `user_id` is an agent's own account (some agent's `runAsUserId` or `chatUserId`): a service user a trigger
/// runs as, not a person. One that cannot be read is not.
pub(super) fn agent_account(facade: &EntityFacade, user_id: &str) -> bool {
    quietly(|| {
        facade
            .find("moqui.agent.AgentDefinition")?
            .condition(Condition::or(vec![
                Condition::equals("runAsUserId", Value::string(user_id)),
                Condition::equals("chatUserId", Value::string(user_id)),
            ]))
            .disable_authz()
            .count()
    })
    .is_ok_and(|count| count > 0)
}

/// Why a run may not take another step, checked at each step as `start_run` and its callers check at the start: its
/// agent was disabled, or its user became external or a guarded account, or lost `AgentUse` or the permission by
/// which the agent is offered to them ([`super::offer_asked`]), which reads as an agent that is not there. A trigger's
/// run as an agent's own account ([`agent_account`]) is that service user's, whose `AgentUse` is the trigger's to
/// check; a trigger that runs as a person is held to theirs. The code and the text of the run's end, or `None`.
fn lost_standing(facade: &EntityFacade, run: &RunRow, agent: &AgentDef) -> Option<(&'static str, String)> {
    if agent.disabled {
        return Some(("agent_disabled", format!("agent {} is disabled", agent.agent_id)));
    }
    if moqui_core::user::models_refused(&run.user_id, moqui_core::user::ModelUse::Agent) {
        return Some(("not_permitted", "the agents are not available to this user".to_string()));
    }
    let service_user = run.trigger_id.is_some() && agent_account(facade, &run.user_id);
    if !service_user && !moqui_core::user::user_has_permission(&run.user_id, "AgentUse").unwrap_or(false) {
        return Some((
            "not_permitted",
            "the run's user no longer has the AgentUse permission".to_string(),
        ));
    }
    if super::offer_asked(run.surface, run.parent_run_id.as_deref(), || service_user) && !agent.offered_to(&run.user_id)
    {
        return Some(("no_agent", format!("there is no agent {}", agent.agent_id)));
    }
    None
}

fn fail(facade: &EntityFacade, sink: &mut EventSink, run_id: &str, code: &str, text: &str) -> Result<Next, Error> {
    sink.emit("error", json!({"code": code, "message": text}));
    quietly(|| transition(facade, sink, run_id, RunState::Failed, &Change::failed(code, text)))?;
    Ok(Next::Stop)
}

fn user_ref(facade: &EntityFacade, user_id: &str) -> Result<UserRef, Error> {
    let row = facade
        .find("moqui.security.UserAccount")?
        .eq("userId", Value::string(user_id))
        .disable_authz()
        .one()?
        .ok_or_else(|| Error::new(format!("there is no user {user_id}")))?;
    Ok(UserRef {
        user_id: user_id.to_string(),
        username: text_of(&row, "username").unwrap_or_else(|| user_id.to_string()),
    })
}

/// Log in as the run's user in the context entered on this thread.
fn login(user: &UserRef) -> Result<(), Error> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    moqui_core::user::internal_login_user(&user.username).map_err(|error| Error::new(error.to_string()))
}

/// Who the context entered on this thread is signed in as, and what narrows them: what the user turned off for agents and
/// the scope of a narrow credential.
type Identity = (Option<String>, Option<Arc<Withheld>>, Option<String>);

fn identity() -> Result<Identity, Error> {
    let user_id = moqui_core::user::current_user_id().map_err(|error| Error::new(error.to_string()))?;
    Ok((user_id, withhold::withheld(), withhold::floor_scope()))
}

/// Be `user`, narrowed as `before`, again on the context entered on this thread, after a tool whose service signed in as
/// someone else there (the job's own work for another user), whether or not it signed back in: a sign-in as another user
/// drops the narrowing. The rest of the step is the run's user's.
fn keep_identity(user: &UserRef, before: &Identity) -> Result<(), Error> {
    if identity()? == *before {
        return Ok(());
    }
    login(user)?;
    ExecutionContext::with_current(|ec| ec.set_agent_origin(ec.carried_origin()));
    Ok(())
}

fn tool_counts(facade: &EntityFacade, run_id: &str) -> Result<HashMap<String, u32>, Error> {
    let mut counts = HashMap::new();
    for row in facade
        .find(TOOL_CALL)?
        .eq("agentRunId", Value::string(run_id))
        .condition(Condition::is_in(
            "statusId",
            ["AgtcRunning", "AgtcDone", "AgtcFailed", "AgtcUnknownOutcome"]
                .into_iter()
                .map(Value::string)
                .collect(),
        ))
        .disable_authz()
        .list()?
        .values()
    {
        *counts.entry(text_of(row, "toolName").unwrap_or_default()).or_insert(0) += 1;
    }
    Ok(counts)
}

fn add_active_time(facade: &EntityFacade, run_id: &str, holder: &Holder, millis: i64) -> Result<(), Error> {
    in_cache_tx(facade, || {
        // a step that paused or ended the run gave its lease up already
        let mut row = held(facade, run_id, holder, Hold::LeaseOrNone)?;
        let carried = int_of(&row, "activeSeconds").unwrap_or(0) * 1000;
        row.set("activeSeconds", Value::I64((carried + millis + 500) / 1000));
        row.update(facade)
    })
}

/// How the tool calls of a step came out.
enum ToolsEnd {
    Continue,
    Paused,
    Canceled,
}

impl Turn {
    fn work(&mut self, target: &Target, started: Instant) -> Result<Next, Error> {
        let facade = self.facade.clone();
        let run_id = self.run.run_id.clone();
        // the input that came meanwhile: an answer resumes a paused call, a message is folded in
        let mut inputs = quietly(|| open_inputs(&facade, &run_id))?;
        // input from a narrowed context marked the run after this step loaded it: a fresh step takes it, narrowed
        if quietly(|| narrowed_since(&facade, &self.run, &inputs))? {
            return Ok(Next::Continue);
        }
        let open: Vec<StoredCall> = quietly(|| last_calls(&facade, &run_id))?
            .into_iter()
            .filter(StoredCall::is_open)
            .collect();
        if !open.is_empty() {
            match self.run_calls(&open, &mut inputs)? {
                ToolsEnd::Continue => {}
                ToolsEnd::Paused => return Ok(Next::Stop),
                ToolsEnd::Canceled => return self.end_canceled(),
            }
        }
        let holder = self.sink.holder().clone();
        // where the next call goes, which decides what it may be told of a worker that keeps to local models
        let kept = quietly(|| super::wall::kept_to(&facade, &self.run.conversation_id))?;
        let private = quietly(|| crate::private::of(&facade, &self.run.conversation_id))?;
        let mut calls = self
            .fallen_back(target)
            .filter(|fallback| super::wall::may_read(kept.as_deref(), fallback))
            .filter(|fallback| private.as_ref().is_none_or(|private| private.may_go(fallback)))
            .unwrap_or_else(|| target.clone());
        let (mut held_local, mut goes, mut told_events) = (false, None, Vec::new());
        let mut moved = false;
        for input in inputs {
            let folded = quietly(|| {
                in_tx(&facade, || {
                    held(&facade, &run_id, &holder, Hold::Lease)?;
                    // read again under its lock: the user may have edited it (its text now) or canceled it (taken)
                    let Some(input) = locked_input(&facade, &input)? else {
                        return Ok(false);
                    };
                    // a second end of a wait the call went on from already: the runtime's, and nothing the user said
                    if input.kind == "wait" {
                        consume_input(&facade, &input.input_id)?;
                        return Ok(false);
                    }
                    if input.kind == "task" {
                        consume_input(&facade, &input.input_id)?;
                        let news = input.data.clone().unwrap_or(Json::Null);
                        let told = super::tasks::tell(&self.factory, &facade, &self.run, &calls, target, &news)?;
                        let Some(told) = told else {
                            return Ok(false);
                        };
                        held_local |= told.holds_local;
                        goes = told.goes;
                        told_events.extend(told.event);
                        super::mode_note::store_parts(&facade, &self.run, &told.parts, &told.metadata)?;
                        return Ok(true);
                    }
                    let tail = input.tail();
                    let said = input
                        .data
                        .as_ref()
                        .and_then(|data| data.get(crate::approval::auto::shown::SAID));
                    let page = input.data.as_ref().and_then(|data| data.get(super::screen_note::PAGE));
                    let metadata = super::message_metadata(tail.as_deref(), page, said);
                    let attachments: Vec<Json> = input
                        .data
                        .as_ref()
                        .and_then(|data| data.get("attachments"))
                        .and_then(Json::as_array)
                        .cloned()
                        .unwrap_or_default();
                    append_message(
                        &facade,
                        &self.run.conversation_id,
                        Some(&run_id),
                        "user",
                        Some(&self.user.user_id),
                        input.client_message_id.as_deref(),
                        &message_parts(&input.text, &attachments),
                        metadata.as_ref(),
                        None,
                    )?;
                    // a user's, and no manager's words nor what the server adds to them
                    let manager = super::workers::FROM_MANAGER;
                    let given = input
                        .client_message_id
                        .as_ref()
                        .is_some_and(|id| id.starts_with(manager));
                    if !given && input.text.contains('@') {
                        let index = crate::skills::SkillIndex::for_audience(
                            &self.factory,
                            &facade,
                            &crate::skills::Audience {
                                user_id: Some(&self.user.user_id),
                                agent_id: Some(&self.agent.agent_id),
                                surface: Some(self.run.surface),
                            },
                        );
                        crate::skills::mention::append(
                            &facade,
                            &index,
                            &self.run.conversation_id,
                            &run_id,
                            &self.user.user_id,
                            self.run.surface,
                            &input.text,
                        )?;
                    }
                    consume_input(&facade, &input.input_id)?;
                    Ok(true)
                })
            })?;
            if let Some(there) = goes.take() {
                (calls, moved) = (there, true);
            }
            if folded {
                self.sink
                    .emit("input.folded", json!({"inputId": input.input_id, "kind": input.kind}));
            }
        }
        for (event, payload) in told_events {
            self.sink.emit(event, payload);
        }
        // the conversation has a local worker's words from here on, so no call of this step goes elsewhere either
        let target = if held_local || moved {
            self.local_only |= held_local;
            self.by_private &= !held_local;
            self.target = Some(calls.clone());
            &calls
        } else {
            target
        };
        if let Some(exhausted) = self.budget.exhausted() {
            // a worker at its turns, and at no other cap, says what it found, in one step more
            let others = Budget {
                caps: RunLimits {
                    max_steps: None,
                    max_tool_calls: None,
                    ..self.budget.caps.clone()
                },
                turn_tool_calls: None,
                ..self.budget.clone()
            }
            .exhausted();
            let turns = matches!(exhausted, Exhausted::Steps | Exhausted::ToolCalls);
            if !(turns && others.is_none() && self.run.parent_run_id.is_some()) {
                return self.at_cap(others.unwrap_or(exhausted));
            }
            self.closing = Some(self.worker_cap(exhausted));
        }
        if let Some(reason) = self.over_quota()? {
            return self.quota_stop(&reason);
        }
        if self.local.cancel.is_canceled() {
            return self.end_canceled();
        }
        self.tell_mode()?;
        let holder = self.sink.holder().clone();
        let window = target.model.context_window;
        super::conversation_note::tell(&self.factory, &self.facade, &self.run, &holder, window);
        crate::agent_watch::tell::tell(&self.factory, &self.facade, &self.run, &holder);
        self.call_model(target, started)
    }

    /// Tell the model the conversation's mode when it changed, and the clients that the run works in it now.
    fn tell_mode(&mut self) -> Result<(), Error> {
        let holder = self.sink.holder().clone();
        let notes = super::mode_note::ModeNotes {
            factory: &self.factory,
            facade: &self.facade,
            run: &self.run,
            agent: &self.agent,
            mode: self.mode,
            holder: &holder,
        };
        if notes.tell()? {
            self.sink.emit(
                "mode.changed",
                json!({"conversationId": self.run.conversation_id, "mode": self.mode.as_str()}),
            );
        }
        Ok(())
    }

    /// The tools of its list that are not turned off.
    fn usable_tools(&self) -> BTreeSet<String> {
        let names = self.offered.iter().map(|offered| offered.tool.spec().name.clone());
        names.filter(|name| !self.tool_off(name)).collect()
    }

    /// Why the user's quota is used up (with the calls in flight), when it is; each attempt of the step's model call is
    /// then admitted with what it may use at most (`CallOptions::quota`).
    fn over_quota(&self) -> Result<Option<String>, Error> {
        let limits = crate::facade(&self.factory).conf().limits.clone();
        let quota =
            quietly(|| crate::usage::check_quota(&self.facade, &limits, &self.run.user_id, "agent", now_millis()))?;
        Ok(quota.exceeded)
    }

    /// The user's quota does not allow the next call: the run fails, saying which limit, what is left of it and where it
    /// is set.
    fn quota_stop(&mut self, reason: &str) -> Result<Next, Error> {
        let facade = self.facade.clone();
        let run_id = self.run.run_id.clone();
        let text = format!("the run reached the user's model usage quota: {reason}");
        fail(&facade, &mut self.sink, &run_id, "budget_exhausted", &text)
    }

    /// What the run's last step left in the provider's cache, when that was the same model and not too long ago.
    fn cached_prompt(&self, target: &Target) -> Option<provider::CachedPrompt> {
        let row = quietly(|| {
            self.facade
                .find("moqui.agent.AgentRunStep")?
                .eq("agentRunId", Value::string(&self.run.run_id))
                .eq("stepSeq", Value::I64(self.run_ref.step_seq - 1))
                .disable_authz()
                .one()
        });
        let row = match row {
            Ok(row) => row?,
            Err(error) => {
                tracing::error!(
                    "the last step of agent run {} could not be read for its cached prompt: {error}",
                    self.run.run_id
                );
                return None;
            }
        };
        if text_of(&row, "modelId").as_deref() != Some(target.model.id.as_str()) {
            return None;
        }
        let count = |field: &str| int_of(&row, field).and_then(|n| u64::try_from(n).ok()).unwrap_or(0);
        let tokens = count("cachedInputTokens") + count("cacheWriteTokens");
        let age = now_millis().saturating_sub(row.get("endedDate").and_then(crate::millis_of)?);
        let left = provider::cache_held(target).checked_sub(Duration::from_millis(u64::try_from(age).unwrap_or(0)))?;
        (tokens > 0).then(|| provider::CachedPrompt {
            tokens,
            until: Instant::now() + left,
        })
    }

    /// The run is at a cap. One that is there by what it set aside for its tasks waits for the next to end, which gives
    /// back what it did not use.
    fn at_cap(&mut self, exhausted: Exhausted) -> Result<Next, Error> {
        if self.budget.only_aside() && self.tasks_open()? {
            return self.wait_for_tasks(&super::tasks::Until::Any);
        }
        self.budget_stop(exhausted)
    }

    fn tasks_open(&self) -> Result<bool, Error> {
        quietly(|| super::tasks::any_open(&self.facade, &self.run.run_id))
    }

    /// Pause, in no call, until what `until` names has come of the run's tasks.
    fn wait_for_tasks(&mut self, until: &super::tasks::Until) -> Result<Next, Error> {
        match self.pause(super::waits::for_tasks(until, None))? {
            ToolsEnd::Canceled => self.end_canceled(),
            _ => Ok(Next::Stop),
        }
    }

    /// What the next model call of the step may use ([`Budget::room`]), what the calls beside its own spent taken off.
    fn room(&self) -> Option<provider::Room> {
        self.budget_now().room()
    }

    /// The budget with what the calls beside the step's own spent so far, for a call that a tool makes too (a judge's).
    fn budget_now(&self) -> Budget {
        let spent = *moqui_lib::sync::lock(&self.side);
        Budget {
            side_tokens: spent.usage.input + spent.usage.output,
            side_cost: spent.cost,
            ..self.budget.clone()
        }
    }

    /// A cap is reached: an interactive run asks whether to go on, a background one fails, and so does a worker at any
    /// cap, as its manager waits for its end and may give it more.
    fn budget_stop(&mut self, exhausted: Exhausted) -> Result<Next, Error> {
        let facade = self.facade.clone();
        let run_id = self.run.run_id.clone();
        // steps, and a standard model's tool calls that follow them, are the user's turns
        let turns = exhausted == Exhausted::Steps
            || (exhausted == Exhausted::ToolCalls && self.budget.turn_tool_calls.is_some());
        if self.run.parent_run_id.is_some() {
            let text = self.worker_cap(exhausted);
            return fail(&facade, &mut self.sink, &run_id, "budget_exhausted", &text);
        }
        if !self.run.caps.interactive() {
            let text = format!("the run reached its {} limit", exhausted.as_str());
            return fail(&facade, &mut self.sink, &run_id, "budget_exhausted", &text);
        }
        let text = match self.budget.caps.max_steps {
            Some(max) if turns => format!("This run reached its limit of {max} turns. Continue?"),
            _ => format!("This run reached its limit of {}. Continue?", exhausted.as_str()),
        };
        let holder = self.sink.holder().clone();
        let question_id = quietly(|| {
            in_tx(&facade, || {
                held(&facade, &run_id, &holder, Hold::Lease)?;
                let mut row = facade.make_value(QUESTION)?;
                row.set_sequenced_id_primary(&facade)?;
                row.set("agentRunId", Value::string(&run_id));
                row.set("userId", Value::string(&self.run.user_id));
                row.set("questionText", Value::string(&text));
                row.set("choicesJson", Value::string(json!(["continue", "stop"]).to_string()));
                row.set("statusId", Value::string("AgqOpen"));
                row.set("createdDate", stamp(now_millis()));
                row.create(&facade)?;
                Ok(text_of(&row, "questionId").unwrap_or_default())
            })
        })?;
        self.sink.emit(
            "question.asked",
            json!({"questionId": question_id, "text": text, "choices": ["continue", "stop"], "kind": "budget",
                "exhausted": exhausted.as_str()}),
        );
        let pause = tools::Pause {
            kind: tools::PauseKind::Budget,
            reference: question_id,
            expires: None,
            event: None,
        };
        quietly(|| {
            transition(
                &facade,
                &mut self.sink,
                &run_id,
                RunState::InputRequired,
                &Change {
                    reason: Some(format!("budget: {}", exhausted.as_str())),
                    pause: Some(pause),
                    ..Change::default()
                },
            )
        })?;
        super::engine(&self.factory).forget_if(&run_id, &self.local);
        Ok(Next::Stop)
    }

    /// Why a worker's run ends at the cap `exhausted`: its manager may send it more.
    fn worker_cap(&self, exhausted: Exhausted) -> String {
        let turns = exhausted == Exhausted::Steps
            || (exhausted == Exhausted::ToolCalls && self.budget.turn_tool_calls.is_some());
        match (exhausted, self.budget.caps.max_steps) {
            (Exhausted::Tokens | Exhausted::Cost, _) => {
                format!("the worker used its share of the {}", exhausted.as_str())
            }
            (Exhausted::Time, _) => "the worker used the time its manager had left".to_string(),
            (_, Some(max)) if turns => format!("the worker reached its limit of {max} turns"),
            _ => format!("the worker reached its limit of {}", exhausted.as_str()),
        }
    }

    /// The end of a worker's last step at its turns: its answer is what it found so far, and with none, its manager is told
    /// that `task_send` lets it go on.
    fn close(&mut self, closing: &str, answered: bool) -> Result<Next, Error> {
        let facade = self.facade.clone();
        let run_id = self.run.run_id.clone();
        let text = if answered {
            closing.to_string()
        } else {
            format!(
                "{closing}, and said nothing of what it found: task_send gives it more turns, with all it read so far"
            )
        };
        let ended = fail(&facade, &mut self.sink, &run_id, "budget_exhausted", &text);
        // the run ends in its model call's step, as on the model's error, and is this node's no more
        super::engine(&self.factory).forget_if(&run_id, &self.local);
        ended
    }

    fn end_canceled(&mut self) -> Result<Next, Error> {
        if self.local.is_lost() {
            return Ok(Next::Stop);
        }
        let facade = self.facade.clone();
        let run_id = self.run.run_id.clone();
        quietly(|| {
            transition(
                &facade,
                &mut self.sink,
                &run_id,
                RunState::Canceled,
                &Change::reason("canceled"),
            )
        })?;
        super::engine(&self.factory).forget_if(&run_id, &self.local);
        Ok(Next::Stop)
    }

    /// The skill catalog of a new conversation: the user's index for the agent and surface, by the agent's pins, the
    /// tools offered, and the first message with the page it was sent from.
    fn catalog(&self, tools: &[provider::ToolSpec], history: &[Message], tail: Option<&str>) -> Catalog {
        let index = crate::skills::SkillIndex::for_audience(
            &self.factory,
            &self.facade,
            &crate::skills::Audience {
                user_id: Some(&self.run.user_id),
                agent_id: Some(&self.agent.agent_id),
                surface: Some(self.run.surface),
            },
        );
        let pins = crate::skills::pins(&self.facade, &self.agent.agent_id);
        let names: Vec<String> = tools.iter().map(|tool| tool.name.clone()).collect();
        let first = history
            .iter()
            .find(|message| message.role == Role::User)
            .map(|message| message.text.as_str())
            .unwrap_or_default();
        let page = tail.and_then(crate::skills::tail_page);
        crate::skills::catalog(
            &index,
            &crate::skills::CatalogInput {
                pins: &pins,
                first_text: first,
                page: page.as_deref(),
                tools: &names,
            },
        )
    }

    /// The request of a call: the conversation's frozen prefix (made now for a new conversation), its history with what
    /// compaction did, and the tail of the newest message; and the history and prefix it was made from.
    fn build_request(&self, target: &Target) -> Result<(ModelRequest, window::History, prompt::FrozenPrefix), Error> {
        let facade = &self.facade;
        let tools: Vec<provider::ToolSpec> = self
            .offered
            .iter()
            .map(|offered| offered.tool.spec().to_provider())
            .collect();
        let conversation_id = self.run.conversation_id.clone();
        let loaded = quietly(|| window::load(facade, &conversation_id))?;
        let (history, tail) = loaded.messages();
        let frozen = quietly(|| {
            let constitution_key = self
                .run
                .constitution
                .as_ref()
                .map(crate::constitution::snapshot::RunConstitution::key);
            let (off, key) = (&self.tools_off, constitution_key.as_deref());
            prompt::freeze_with(facade, &conversation_id, &tools, off, key, || {
                let mut catalog = self.catalog(&tools, &history, tail.as_deref());
                if let Some(size) = target
                    .model
                    .behavior
                    .catalog_size
                    .and_then(|size| usize::try_from(size).ok())
                {
                    if catalog.entries.len() > size {
                        catalog.more += catalog.entries.len() - size;
                        catalog.entries.truncate(size);
                    }
                }
                let user_facts = crate::facts::collect(&self.factory, facade, &self.run.user_id, &self.agent.agent_id);
                let facts = &user_facts.facts;
                let memory =
                    prompt::user_memory(facade, &self.run.user_id, &self.agent.agent_id).unwrap_or_else(|error| {
                        tracing::error!("the agent memory of {} could not be read: {error}", self.run.user_id);
                        Vec::new()
                    });
                let fact = |label: &str| {
                    facts
                        .iter()
                        .find(|(name, _)| name == label)
                        .map(|(_, value)| value.clone())
                };
                let vars = PromptVars {
                    user_name: fact("name")
                        .or_else(|| fact("username"))
                        .unwrap_or_else(|| "the user".to_string()),
                    language_name: prompt::language_name(fact("locale").as_deref()),
                    room_name: crate::chat::room_name(facade, &conversation_id).unwrap_or_default(),
                    agent_name: crate::name::assistant_name(&self.agent.agent_id, &self.run.user_id, self.run.surface),
                    ..PromptVars::default()
                };
                let constitution = self
                    .run
                    .constitution
                    .as_ref()
                    .and_then(|picked| {
                        // the conversation's domains, set at its start (its agent's and its screen's, AS31)
                        let domains = crate::constitution::snapshot::kept_domains(facade, &conversation_id)
                            .unwrap_or_else(|| self.agent.constitution_domains.clone());
                        let compact = crate::constitution::snapshot::compact_for(target.model.context_window);
                        let has = |name: &str| tools.iter().any(|tool| tool.name == name);
                        let looks_up = has("find_tools") && has("run_tool");
                        crate::constitution::snapshot::section(facade, picked, &domains, compact, looks_up)
                    })
                    .unwrap_or_default();
                let instructions = self
                    .agent
                    .row
                    .as_ref()
                    .map(|row| prompt::agent_instructions(&self.factory, row))
                    .unwrap_or_default();
                prompt::build_prefix(
                    &PromptTexts::of(&self.factory),
                    &PrefixSpec {
                        agent_id: &self.agent.agent_id,
                        surface: self.run.surface,
                        variant: target.model.behavior.prompt_variant,
                        vars: &vars,
                        agent_instructions: &instructions,
                        constitution: &constitution,
                        org_instructions: &user_facts.org_instructions,
                        catalog: &catalog,
                        user_facts: facts,
                        memory: &memory,
                        tools: &tools,
                        tool_mode: target.model.behavior.tool_mode,
                    },
                )
            })
        })?;
        let request = request_from(&frozen, &loaded, target, &conversation_id);
        Ok((request, loaded, frozen))
    }

    /// The intent pre-call (`intent-prefilter="hint"`, plan 7.9): before the first call for a new user message, a tiny
    /// call names its likely intent, which goes into the message's stored tail as `likely: data`, so every later call
    /// sends the same bytes. A call that fails or answers no intent adds nothing. Out: whether the tail changed.
    fn intent_hint(&self, target: &Target, history: &mut window::History) -> bool {
        // a note of the mode may follow the message
        let Some(at) = history.entries.iter().rposition(|entry| !entry.message.note) else {
            return false;
        };
        let entry = &history.entries[at];
        if target.model.behavior.no_side_calls
            || entry.message.role != Role::User
            || entry.tail.as_deref().is_some_and(|tail| tail.contains("\nlikely: "))
        {
            return false;
        }
        let prompt = PromptTexts::of(&self.factory).intent;
        if prompt.is_empty() {
            return false;
        }
        let message: String = entry.message.text.chars().take(600).collect();
        let request = ModelRequest {
            system: vec![prompt],
            history: vec![Message::user(format!(
                "route({})",
                json!(prompt::elide_markers(&message))
            ))],
            reasoning: Some(crate::conf::ReasoningLevel::None),
            max_output: Some(16),
            ..ModelRequest::default()
        };
        let llm = crate::facade(&self.factory);
        let mut options = self.side_options(&llm, Duration::from_secs(30));
        let reply = provider::call(target, &request, &mut options);
        moqui_lib::sync::lock(&self.side).add(&reply);
        let Some(intent) = (reply.finish == Finish::Stop)
            .then(|| crate::json_mode::parse_intent(&reply.text))
            .flatten()
        else {
            tracing::info!(
                "the intent pre-call of agent run {} answered no intent ({})",
                self.run.run_id,
                reply.finish.as_str()
            );
            return false;
        };
        let tail = crate::json_mode::tail_with_intent(entry.tail.as_deref().unwrap_or("<context>\n</context>"), intent);
        let message_id = entry.message_id.clone();
        let mut metadata = entry.metadata.clone();
        metadata.insert("tail".to_string(), json!(tail));
        let holder = self.sink.holder().clone();
        let stored = quietly(|| {
            in_tx(&self.facade, || {
                held(&self.facade, &self.run.run_id, &holder, Hold::Lease)?;
                self.facade
                    .find(MESSAGE)?
                    .eq("agentMessageId", Value::string(&message_id))
                    .disable_authz()
                    .update_all([(
                        "metadataJson".to_string(),
                        Value::string(Json::Object(metadata.clone()).to_string()),
                    )])
                    .map(|_| ())
            })
        });
        if let Err(error) = stored {
            tracing::error!(
                "the intent hint of agent run {} could not be stored: {error}",
                self.run.run_id
            );
            return false;
        }
        let entry = &mut history.entries[at];
        entry.tail = Some(tail);
        entry.metadata = metadata;
        true
    }

    /// The options of a call besides the turn's own (the intent hint, the schema repair): logged as the run's, no
    /// streaming, no retries past the provider's.
    fn side_options<'a>(&'a self, llm: &'a crate::LlmFacade, limit: Duration) -> CallOptions<'a> {
        let mut options = CallOptions::new(CallSource::Agent);
        options.user_id = Some(self.run.user_id.clone());
        options.run_id = Some(self.run.run_id.clone());
        options.step_seq = Some(self.run_ref.step_seq);
        options.cancel = self.local.cancel.clone();
        options.deadline = Some(Instant::now() + limit);
        options.length_retry = false;
        options.quota = Some("agent");
        options.room = self.room();
        options.recorder = Some(Recorder {
            llm,
            facade: &self.facade,
        });
        options
    }

    /// Where this step's calls go in place of `target`, whose endpoint the run found down. A private conversation's may be
    /// elsewhere, which its caller checks against what its user was told.
    fn fallen_back(&self, target: &Target) -> Option<Target> {
        fallen_back(
            &self.factory,
            &self.run.run_id,
            target,
            self.local_only && !self.by_private,
        )
    }

    /// End the run before it sends a private conversation to `target`, elsewhere and not told of yet: its user is told now,
    /// and their next message goes there ([`crate::private`]).
    fn stop_private(&mut self, private: &crate::private::Privacy, target: &Target) -> Result<Next, Error> {
        quietly(|| crate::private::tell(&self.facade, private, target))?;
        let facade = self.facade.clone();
        let run_id = self.run.run_id.clone();
        let text = crate::private::told_text(target);
        fail(&facade, &mut self.sink, &run_id, crate::private::TOLD_CODE, &text)
    }

    fn call_model(&mut self, target: &Target, started: Instant) -> Result<Next, Error> {
        let facade = self.facade.clone();
        let run_id = self.run.run_id.clone();
        // an endpoint this run found down: its fallback at once, with its window, not the timeouts again
        let kept = quietly(|| super::wall::kept_to(&facade, &self.run.conversation_id))?;
        // read at each call: its user may have made it private, or been told where it goes, since the step began
        let private = quietly(|| crate::private::of(&facade, &self.run.conversation_id))?;
        let may_read = |target: &Target| {
            super::wall::may_read(kept.as_deref(), target)
                && private.as_ref().is_none_or(|private| private.may_go(target))
        };
        let remembered = self.fallen_back(target).filter(may_read);
        let target = remembered.as_ref().unwrap_or(target);
        if let Some(private) = private.as_ref().filter(|private| !private.may_go(target)) {
            return self.stop_private(private, target);
        }
        if self.local_only && !self.by_private && !target.endpoint.local {
            let text = format!("this run keeps to local models, and model {} is not", target.model.id);
            return fail(&facade, &mut self.sink, &run_id, "no_model", &text);
        }
        if !may_read(target) {
            let text = format!(
                "This conversation has the answer of a local worker that you sent to another provider than the one of model {}, \
                 so it keeps to that one. Choose the model it had then, or start a new conversation.",
                target.model.id
            );
            return fail(&facade, &mut self.sink, &run_id, "no_model", &text);
        }
        let (mut request, mut history, frozen) = self.build_request(target)?;
        if target.model.behavior.intent_hint && self.intent_hint(target, &mut history) {
            request = request_from(&frozen, &history, target, &self.run.conversation_id);
        }
        let holder = self.sink.holder().clone();
        let screens = super::screen_note::ScreenNotes {
            factory: &self.factory,
            facade: &self.facade,
            conversation_id: Some(&self.run.conversation_id),
            user_id: &self.user.user_id,
            agent: &self.agent,
            surface: self.run.surface,
            policy: &self.policy,
            usable: self.usable_tools(),
        };
        if screens.tell(&mut history, &self.run, &holder)? {
            request = request_from(&frozen, &history, target, &self.run.conversation_id);
        }
        let json_tools = frozen.json_tools;
        let window = Window::for_agent(
            &target.model,
            None,
            target.reasoning != crate::conf::ReasoningLevel::None,
            self.agent.min_context_window,
        );
        let compactor = Compactor {
            factory: &self.factory,
            facade: &self.facade,
            run_id: &self.run.run_id,
            conversation_id: &self.run.conversation_id,
            user_id: &self.run.user_id,
            step_seq: self.run_ref.step_seq,
            holder: &holder,
            cancel: &self.local.cancel,
            side: &self.side,
            room: self.room(),
            notes: super::mode_note::ModeNotes {
                factory: &self.factory,
                facade: &self.facade,
                run: &self.run,
                agent: &self.agent,
                mode: self.mode,
                holder: &holder,
            },
            screens,
        };
        let mut compactions = Vec::new();
        // the user asked to summarize the earlier messages (the drawer, plan AS10): this run's first call does it,
        // whatever the watermark, inside the run's lease, budget and call log
        if compactor.take_summarize_request()? {
            let outcome = compactor.run(target, &request, &mut history, &window, How::Asked)?;
            if outcome.changed() {
                request = request_from(&frozen, &history, target, &self.run.conversation_id);
                compactions.push(outcome);
            }
        }
        // the window (plan 7.8): compacted in stages only over the high watermark, so the calls between compactions
        // share the prefix cache
        let estimate = estimate(&request, &history, target);
        if window::needs_compaction(estimate, &window) || image_tokens::over_limits(&request, target) {
            let outcome = compactor.run(target, &request, &mut history, &window, How::Watermark)?;
            request = request_from(&frozen, &history, target, &self.run.conversation_id);
            let full = outcome.full;
            compactions.push(outcome);
            if full {
                for outcome in &compactions {
                    self.sink
                        .emit("compaction", compaction_event(self.run_ref.step_seq, outcome));
                }
                self.settle_side()?;
                return fail(
                    &facade,
                    &mut self.sink,
                    &run_id,
                    "context_full",
                    "This conversation no longer fits the model's context window. Start a new conversation, or use a \
                     model with a larger window.",
                );
            }
        }
        compactor.settle_images(target, &frozen, &mut history, &mut request)?;
        let access = tools::documents::Access::of(
            &self.run.caps,
            &self.policy,
            |name| self.tool_off(name),
            || self.offered.iter().any(|entry| entry.tool.spec().name == "source"),
        );
        if (self.run.surface == crate::prompt::Surface::Job || access.dev)
            && (access.read || access.info || access.search)
            && tools::documents::linked(&self.agent, self.run.surface)
        {
            crate::assist::documents::prepare(&self.facade, &self.user.user_id, &self.run.conversation_id, access.dev)?;
        }
        self.local.documents.send(
            &mut request,
            target,
            tools::documents::Caller {
                facade: &self.facade,
                agent: &self.agent,
                user: &self.user.user_id,
                surface: self.run.surface,
                run: &self.run_ref,
                access,
            },
            |r| self::estimate(r, &history, target) <= window.budget && !image_tokens::over_limits(r, target),
        );
        closed(self.closing.is_some(), &mut request);
        let mut message = quietly(|| -> Result<EntityValue, Error> {
            let mut row = facade.make_value(MESSAGE)?;
            row.set_sequenced_id_primary(&facade)?;
            Ok(row)
        })?;
        let message_id = text_of(&message, "agentMessageId").unwrap_or_default();
        let step_seq = self.run_ref.step_seq;
        self.sink.emit(
            "message.start",
            json!({"messageId": message_id, "role": "assistant", "stepSeq": step_seq, "model": target.model.id}),
        );
        quietly(|| self.sink.flush_logged());
        let llm = crate::facade(&self.factory);
        let deadline = self.budget.caps.max_run_seconds.map(|max| {
            let left = i64::try_from(max.saturating_mul(1000)).unwrap_or(i64::MAX) - self.budget.active_ms;
            started + Duration::from_millis(u64::try_from(left.max(30_000)).unwrap_or(30_000))
        });
        // a provider's overflow compacts at once, whatever the estimate said
        let closing = self.closing.is_some();
        let mut overflowed = None;
        let mut compact = |_: &ModelRequest| -> Option<ModelRequest> {
            let outcome = match compactor.run(target, &request, &mut history, &window, How::Overflow) {
                Ok(outcome) => outcome,
                Err(error) => {
                    tracing::error!(
                        "agent run {} could not be compacted after an overflow: {error}",
                        compactor.run_id
                    );
                    return None;
                }
            };
            let smaller = (outcome.changed() && !outcome.full)
                .then(|| request_from(&frozen, &history, target, compactor.conversation_id))
                .map(|smaller| {
                    let mut smaller = ModelRequest {
                        pictures: request.pictures.clone(),
                        ..smaller
                    };
                    closed(closing, &mut smaller);
                    smaller
                });
            overflowed = Some(outcome);
            smaller
        };
        // a compaction of this step rewrote the prompt the cache holds
        let cached = compactions.is_empty().then(|| self.cached_prompt(target)).flatten();
        let room = self.room();
        let sink = &mut self.sink;
        // the program of a write_ui call as it streams, for the canvas's canvas.delta
        let mut canvases = crate::ui::StreamingPrograms::default();
        let mut on_signal = |signal: Signal<'_>| match signal {
            // a JSON-mode reply is protocol text: its answer is sent once it is read
            Signal::Event(ProviderEvent::Text { .. }) if json_tools => {}
            Signal::Event(ProviderEvent::Text { delta, .. }) => sink.text_delta(&message_id, 0, delta),
            Signal::Event(ProviderEvent::Reasoning { delta }) => {
                sink.live("reasoning.delta", json!({"messageId": message_id, "text": delta}));
            }
            Signal::Event(ProviderEvent::ToolStart { index, call_id, name }) => {
                canvases.start(*index, name);
                sink.live(
                    "tool.args",
                    json!({"messageId": message_id, "index": index, "callId": call_id, "name": name, "text": ""}),
                );
            }
            Signal::Event(ProviderEvent::ToolArgs { index, delta }) => {
                sink.live(
                    "tool.args",
                    json!({"messageId": message_id, "index": index, "text": delta}),
                );
                if let Some(mut payload) = canvases.args(*index, delta) {
                    payload["messageId"] = json!(message_id);
                    sink.live("canvas.delta", payload);
                }
            }
            Signal::Event(_) => {}
            Signal::Restart { attempt, reason } => sink.restart(&message_id, attempt, reason),
        };
        let mut options = CallOptions::new(CallSource::Agent);
        options.user_id = Some(self.run.user_id.clone());
        options.run_id = Some(run_id.clone());
        options.step_seq = Some(step_seq);
        options.cancel = self.local.cancel.clone();
        options.deadline = deadline;
        options.nudge = Some(nudge(closing).to_string());
        // each attempt (a retry, the larger-output re-ask, the nudge) is admitted with what it may use
        options.quota = Some("agent");
        options.cached = cached;
        options.room = room;
        options.compact = Some(&mut compact);
        options.recorder = Some(Recorder {
            llm: &llm,
            facade: &facade,
        });
        options.sink = Some(&mut on_signal);
        debug_assert!(
            !moqui_core::transaction::thread_in_transaction(),
            "no transaction may be open across a model call"
        );
        let first_request = request.clone();
        let mut reply = provider::call(target, &first_request, &mut options);
        drop(options);
        // the bound endpoint could not be reached and nothing came back: once more on the binding's fallback or a local
        // endpoint (plans/archive/Chat-Mesh.md §4.5), with no compaction of its own
        let registry = llm.registry(&facade);
        let fallback = unreachable_fallback(&registry, target, &reply, self.local_only)
            .filter(may_read)
            .or_else(|| {
                unreachable_fallback(&registry, target, &reply, true).filter(|_| kept.is_some() || private.is_some())
            });
        // no other local model for a private conversation: where it would go without that, when its user was told of it
        let fallback = match (&private, fallback) {
            (Some(private), None) if unreachable(&reply) => {
                match model::elsewhere(&registry, &facade, &self.agent, &self.run)
                    .filter(|next| next.endpoint.id != target.endpoint.id)
                {
                    Some(next) if may_read(&next) => Some(Target {
                        fell_back_from: Some(target.model.id.clone()),
                        ..next
                    }),
                    Some(next) if super::wall::may_read(kept.as_deref(), &next) => {
                        self.settle_side()?;
                        return self.stop_private(private, &next);
                    }
                    _ => None,
                }
            }
            (_, fallback) => fallback,
        };
        if let Some(fallback) = &fallback {
            tracing::warn!(
                "agent run {run_id} step {step_seq}: model {} could not be reached ({}); trying {}",
                target.model.id,
                reply.finish.error().map(ToString::to_string).unwrap_or_default(),
                fallback.model.id
            );
            let mut again = request_from(&frozen, &history, fallback, &self.run.conversation_id);
            if image_tokens::over_limits(&again, fallback) {
                let window = Window::for_agent(&fallback.model, None, false, self.agent.min_context_window);
                compactions.push(compactor.run(fallback, &again, &mut history, &window, How::Watermark)?);
                again = request_from(&frozen, &history, fallback, &self.run.conversation_id);
            }
            compactor.settle_images(fallback, &frozen, &mut history, &mut again)?;
            closed(self.closing.is_some(), &mut again);
            let mut options = CallOptions::new(CallSource::Agent);
            options.user_id = Some(self.run.user_id.clone());
            options.run_id = Some(run_id.clone());
            options.step_seq = Some(step_seq);
            options.cancel = self.local.cancel.clone();
            options.deadline = deadline;
            options.nudge = Some(nudge(closing).to_string());
            options.quota = Some("agent");
            options.room = room;
            options.recorder = Some(Recorder {
                llm: &llm,
                facade: &facade,
            });
            options.sink = Some(&mut on_signal);
            reply = provider::call(fallback, &again, &mut options);
            drop(options);
            request = again;
        }
        if let Some(fallback) = &fallback {
            down_endpoints(&self.factory).remember(&run_id, &target.endpoint.id, fallback);
        }
        let target = fallback.as_ref().unwrap_or(target);
        self.note_fallback(target);
        if let Some(outcome) = overflowed.take() {
            compactions.push(outcome);
            request = request_from(&frozen, &history, target, &self.run.conversation_id);
        }
        if self.local.is_lost() {
            // another node has the run: its reply is not this node's to store
            return Ok(Next::Stop);
        }
        let sent_chars = crate::tokens::RequestChars::sent(&request, target).total();
        // an image's tokens are an estimate of their own, so a request with one teaches nothing of its text
        let sent_image_tokens = ImageRule::of(target).of_request(&request);
        if reply.usage.input > 0 && sent_image_tokens == 0 {
            crate::tokens::observe(
                &target.model,
                sent_chars,
                reply.usage.input,
                crate::tokens::cjk_share(&request.system_text()),
            );
        }
        // JSON tool mode: the reply is one protocol object (one retry when it is not); native mode: calls written as
        // text are taken as calls
        let mut raw = None;
        let answered = matches!(reply.finish, Finish::Stop | Finish::Length | Finish::ToolCalls);
        if json_tools && answered && reply.tool_calls.is_empty() {
            raw = self.read_json_reply(target, &request, &mut reply);
            if !reply.text.is_empty() {
                self.sink.text_delta(&message_id, 0, &reply.text);
            }
        } else if answered && reply.tool_calls.is_empty() && !reply.text.is_empty() {
            let names: Vec<&str> = self
                .offered
                .iter()
                .map(|offered| offered.tool.spec().name.as_str())
                .collect();
            if let Some((calls, rest)) = crate::json_mode::leaked_calls(&reply.text, &names) {
                tracing::info!(
                    "agent run {run_id} step {step_seq}: {} tool call(s) written as text were taken as calls",
                    calls.len()
                );
                self.sink
                    .restart(&message_id, reply.attempts + 1, "tool calls written as text");
                reply.tool_calls = calls
                    .into_iter()
                    .enumerate()
                    .map(|(index, (name, arguments))| provider::ToolCall {
                        id: format!("text_{run_id}_{step_seq}_{index}"),
                        name,
                        arguments,
                    })
                    .collect();
                // what the model wrote, which a replay plays again
                raw = Some(std::mem::replace(&mut reply.text, rest));
                reply.finish = Finish::ToolCalls;
                if !reply.text.is_empty() {
                    self.sink.text_delta(&message_id, 0, &reply.text);
                }
            }
        }
        if !reply.text.is_empty() {
            self.sink.part_done(&message_id, 0);
        }
        for outcome in &compactions {
            self.sink.emit("compaction", compaction_event(step_seq, outcome));
        }
        self.settle_side()?;
        if !reply.reasoning.is_empty() {
            self.sink.emit(
                "reasoning.summary",
                json!({"messageId": message_id, "text": reply.reasoning.chars().take(500).collect::<String>()}),
            );
        }
        // the provider's count of this request anchors the next estimate (only a call made once counts it alone)
        let mut metadata = serde_json::Map::new();
        if let Some(raw) = &raw {
            metadata.insert("raw".to_string(), json!(raw));
        }
        if steady::has_images(&request.history) {
            metadata.insert(steady::FORM.to_string(), json!(steady::form(target)));
        }
        if reply.attempts == 1 && reply.usage.input > 0 {
            message.set(
                "tokenCount",
                Value::I64(i64::try_from(reply.usage.input).unwrap_or(i64::MAX)),
            );
            metadata.insert("promptChars".to_string(), json!(sent_chars));
            if sent_image_tokens > 0 {
                metadata.insert("promptImageTokens".to_string(), json!(sent_image_tokens));
            }
        }
        // links no tool returned are made plain in every assistant text before it is stored, a step's that also calls
        // a tool included, so a conversation read again (a reload, another tab) shows none live (plan 7.7, SEC-AI-92)
        let mut invented = Vec::new();
        let links = tools::format::may_link(&reply.text);
        let records = reply.text.contains("[[record:");
        if links || records {
            let seen = quietly(|| seen_references(&facade, &self.run.conversation_id)).unwrap_or_else(|error| {
                tracing::error!("the references of agent run {run_id} could not be read: {error}");
                tools::format::Seen::default()
            });
            if links {
                let checked = tools::format::check_answer(&reply.text, &seen);
                if !checked.invented.is_empty() {
                    reply.text = tools::format::stored_text(&checked);
                    self.sink.emit(
                        "answer.references",
                        json!({"messageId": message_id, "invented": checked.invented, "text": reply.text}),
                    );
                    invented = checked.invented;
                }
            }
            // the record chips of the records a tool showed with their path; any other reference stays its label
            // (plans/archive/LLM-A2A-Assist2.md AS16)
            let chips = if records {
                tools::format::record_chips(&reply.text, &seen)
            } else {
                serde_json::Map::new()
            };
            if !chips.is_empty() {
                self.sink
                    .emit("answer.chips", json!({"messageId": message_id, "chips": chips}));
                metadata.insert("chips".to_string(), Json::Object(chips));
            }
        }
        let metadata = (!metadata.is_empty()).then_some(Json::Object(metadata));
        if self.closing.is_some() {
            // a call of a model that takes tools from the prompt's text, which this step offers none
            reply.tool_calls.clear();
            reply.bad_tool_calls.clear();
        }
        let calls = quietly(|| self.store_reply(target, &reply, &mut message, metadata.as_ref()))?;
        self.budget.steps += 1;
        self.budget.tokens += reply.usage.input + reply.usage.output;
        self.budget.cost += reply.cost.unwrap_or_default();
        // the share of the prompt read from the provider's cache: a chat template that breaks the cache shows here
        let cache_ratio = cache_ratio(reply.usage.cached_input, reply.usage.input);
        self.sink.emit(
            "usage",
            json!({"stepSeq": step_seq, "modelId": target.model.id, "input": reply.usage.input, "cachedInput": reply.usage.cached_input,
                "cacheRatio": cache_ratio, "output": reply.usage.output, "reasoning": reply.usage.reasoning,
                "cost": reply.cost.map(|cost| cost.to_string())}),
        );
        if compactions.is_empty()
            && step_seq > 1
            && reply.usage.input > 2048
            && cache_ratio.is_some_and(|ratio| ratio < 0.5)
            && reply.usage.cached_input > 0
        {
            tracing::warn!(
                "agent run {run_id} step {step_seq}: only {:.0}% of the prompt came from model {}'s cache with no \
                 compaction; its chat template may change earlier messages",
                cache_ratio.unwrap_or(0.0) * 100.0,
                target.model.id
            );
        }
        quietly(|| self.sink.flush_logged());
        let canceled = self.local.cancel.is_canceled() || reply.finish == Finish::Canceled;
        if canceled {
            return self.end_canceled();
        }
        // an attempt the quota refused (it may use more than is left): stopped as at a used-up quota
        if let Some(reason) = provider::quota_refused(&reply.finish) {
            return self.quota_stop(reason);
        }
        // what is left of its budget does not hold the call
        if provider::room_refused(&reply.finish) {
            return if self.run.parent_run_id.is_some() {
                let tokens = self.budget.caps.max_cost.is_none() || target.model.prices.is_unknown();
                self.budget_stop(if tokens { Exhausted::Tokens } else { Exhausted::Cost })
            } else if self.tasks_open()? {
                self.wait_for_tasks(&super::tasks::Until::Any)
            } else {
                // they ended meanwhile, and what they did not use is the run's again
                Ok(Next::Continue)
            };
        }
        if let Some(closing) = self.closing.clone() {
            let answered = matches!(reply.finish, Finish::Stop | Finish::ToolCalls | Finish::Length)
                && !reply.text.trim().is_empty();
            return self.close(&closing, answered);
        }
        match &reply.finish {
            Finish::Stop | Finish::ToolCalls | Finish::Length => {
                if reply.cut_tool_calls > 0 {
                    tracing::warn!(
                        "agent run {run_id} step {step_seq}: {} tool calls were cut at the output limit and dropped",
                        reply.cut_tool_calls
                    );
                }
                let open: Vec<StoredCall> = calls.into_iter().filter(StoredCall::is_open).collect();
                let any_calls = !reply.tool_calls.is_empty() || !reply.bad_tool_calls.is_empty();
                if any_calls {
                    return match self.run_calls(&open, &mut Vec::new())? {
                        ToolsEnd::Continue => Ok(Next::Continue),
                        ToolsEnd::Paused => Ok(Next::Stop),
                        ToolsEnd::Canceled => self.end_canceled(),
                    };
                }
                let reason =
                    (reply.finish == Finish::Length).then(|| "the answer was cut at the output limit".to_string());
                // links to /apps/ paths no tool returned are invented references (plan 7.7), made plain before the
                // text was stored: the evaluation counts them
                let mut result = json!({"text": reply.text, "messageId": message_id});
                if !invented.is_empty() {
                    result["invented"] = json!(invented);
                }
                quietly(|| {
                    transition(
                        &facade,
                        &mut self.sink,
                        &run_id,
                        RunState::Completed,
                        &Change {
                            reason,
                            result: Some(result),
                            unless_input: true,
                            ..Change::default()
                        },
                    )
                })?;
                if quietly(|| load_run(&facade, &run_id))?.is_some_and(|run| run.state == RunState::Working) {
                    // what came during this step is folded in by the next one, which answers it; else its tasks are
                    // open: the answer is shown, and the run ends once they did
                    if quietly(|| open_inputs(&facade, &run_id))?.is_empty() {
                        return self.wait_for_tasks(&super::tasks::Until::All);
                    }
                    return Ok(Next::Continue);
                }
                super::engine(&self.factory).forget_if(&run_id, &self.local);
                Ok(Next::Stop)
            }
            other => {
                let (code, text) = match other {
                    Finish::Error(error) => (
                        error.class.as_str().to_string(),
                        crate::usage::redact(&error.to_string(), &[]),
                    ),
                    Finish::Empty => ("empty".to_string(), "the model answered nothing".to_string()),
                    Finish::ContextOverflow => (
                        "context_overflow".to_string(),
                        "the conversation is over the model's context window".to_string(),
                    ),
                    Finish::ContentFilter => (
                        "content_filter".to_string(),
                        "the provider's content filter stopped the answer".to_string(),
                    ),
                    Finish::Refusal => ("refusal".to_string(), declined_text(reply.declined.as_ref())),
                    _ => (other.as_str().to_string(), other.as_str().replace('_', " ")),
                };
                let ended = fail(&facade, &mut self.sink, &run_id, &code, &text);
                super::engine(&self.factory).forget_if(&run_id, &self.local);
                ended
            }
        }
    }

    /// Say it when the model that answers in another's place changes: the event `model.fallback` as one begins, as
    /// another takes over, and with `ended` as the run's own model answers again; and the run's
    /// `fellBackFromModelId`, the last one stood in for. `target` is where this step's call went; the step before
    /// says what was told already, so a restart repeats nothing. A row that cannot be read or written is logged.
    fn note_fallback(&mut self, target: &Target) {
        let before = self
            .run
            .fell_back_from
            .is_some()
            .then(|| self.last_fallback())
            .flatten();
        let now = target
            .fell_back_from
            .clone()
            .map(|from| (from, target.model.id.clone()));
        if now == before {
            return;
        }
        let step_seq = self.run_ref.step_seq;
        let Some((from, to)) = now else {
            if let Some((from, _)) = before {
                self.sink.emit(
                    "model.fallback",
                    json!({"stepSeq": step_seq, "from": from, "to": target.model.id, "ended": true}),
                );
            }
            return;
        };
        self.sink
            .emit("model.fallback", json!({"stepSeq": step_seq, "from": from, "to": to}));
        let facade = self.facade.clone();
        let run_id = self.run.run_id.clone();
        let holder = self.sink.holder().clone();
        let noted = quietly(|| {
            in_tx(&facade, || {
                let mut row = held(&facade, &run_id, &holder, Hold::LeaseOrNone)?;
                row.set("fellBackFromModelId", Value::string(&from));
                row.update(&facade)
            })
        });
        if let Err(error) = noted {
            tracing::error!("agent run {run_id}: its fallback from model {from} was not recorded: {error}");
        }
    }

    /// The fallback of the step before this one: the model stood in for, and the one that answered.
    fn last_fallback(&self) -> Option<(String, String)> {
        let read = quietly(|| {
            self.facade
                .find("moqui.agent.AgentRunStep")?
                .eq("agentRunId", Value::string(&self.run.run_id))
                .eq("stepSeq", Value::I64(self.run_ref.step_seq - 1))
                .disable_authz()
                .one()
        });
        let row = read
            .inspect_err(|error| {
                tracing::error!(
                    "the last step of agent run {} could not be read: {error}",
                    self.run.run_id
                );
            })
            .ok()
            .flatten()?;
        Some((text_of(&row, "fellBackFromModelId")?, text_of(&row, "modelId")?))
    }

    /// Count what the side calls spent in the run's budget and its totals (`AgentRun` tokens and cost), under the lease.
    fn settle_side(&mut self) -> Result<(), Error> {
        let spent = std::mem::take(&mut *moqui_lib::sync::lock(&self.side));
        if spent.usage.input + spent.usage.output == 0 && spent.cost.is_zero() {
            return Ok(());
        }
        self.budget.tokens += spent.usage.input + spent.usage.output;
        self.budget.cost += spent.cost;
        (self.budget.side_tokens, self.budget.side_cost) = Default::default();
        let facade = self.facade.clone();
        let run_id = self.run.run_id.clone();
        let holder = self.sink.holder().clone();
        quietly(|| {
            in_tx(&facade, || {
                let mut row = held(&facade, &run_id, &holder, Hold::LeaseOrNone)?;
                let add = |row: &EntityValue, field: &str, value: u64| {
                    Value::I64(int_of(row, field).unwrap_or(0) + i64::try_from(value).unwrap_or(i64::MAX))
                };
                row.set("inputTokens", add(&row, "inputTokens", spent.usage.input));
                row.set(
                    "cachedInputTokens",
                    add(&row, "cachedInputTokens", spent.usage.cached_input),
                );
                row.set("outputTokens", add(&row, "outputTokens", spent.usage.output));
                let cost = crate::decimal_of(&row, "cost").unwrap_or_default() + spent.cost;
                row.set("cost", Value::Decimal(cost));
                row.update(&facade)
            })
        })
    }

    /// A JSON-mode reply (plan 7.9) read as the protocol's object: a call, or the answer. One that is not a valid object
    /// is asked again once with the protocol's reminder; plain text is the answer. Out: the model's own text, kept as
    /// the message's `raw` when it is not what is stored, so the next request sends the bytes the model wrote.
    fn read_json_reply(
        &mut self,
        target: &Target,
        request: &ModelRequest,
        reply: &mut provider::Reply,
    ) -> Option<String> {
        use crate::json_mode::{self, Parsed};
        let mut parsed = json_mode::parse_reply(&reply.text);
        if let Parsed::Invalid(why) = &parsed {
            tracing::info!(
                "agent run {} step {}: the JSON-mode reply is not a protocol object ({why}); asking once more",
                self.run.run_id,
                self.run_ref.step_seq
            );
            let mut again = request.clone();
            tools::documents::omit(&mut again);
            again.history.push(Message::assistant(reply.text.clone()));
            again.history.push(Message::user(json_mode::RETRY_NOTE));
            let llm = crate::facade(&self.factory);
            let mut options = self.side_options(&llm, Duration::from_secs(300));
            let second = provider::call(target, &again, &mut options);
            drop(options);
            let mut usage = reply.usage;
            usage.add(&second.usage);
            let cost = match (reply.cost, second.cost) {
                (Some(first), Some(more)) => Some(first + more),
                (first, more) => first.or(more),
            };
            let mut call_ids = std::mem::take(&mut reply.call_ids);
            call_ids.extend(second.call_ids.iter().cloned());
            let attempts = reply.attempts + second.attempts;
            if matches!(second.finish, Finish::Stop | Finish::Length | Finish::ToolCalls) {
                *reply = second;
            }
            reply.usage = usage;
            reply.cost = cost;
            reply.call_ids = call_ids;
            reply.attempts = attempts;
            parsed = match json_mode::parse_reply(&reply.text) {
                // still no object: the text is the answer
                Parsed::Invalid(_) => Parsed::Reply(reply.text.trim().to_string()),
                other => other,
            };
        }
        let written = reply.text.clone();
        match parsed {
            Parsed::Call { name, args } => {
                reply.tool_calls = vec![provider::ToolCall {
                    // unique in the conversation: the window and the canvases find a call by its id
                    id: format!("json_{}_{}_0", self.run.run_id, self.run_ref.step_seq),
                    name,
                    arguments: args,
                }];
                reply.text = String::new();
                reply.finish = Finish::ToolCalls;
                Some(written)
            }
            Parsed::Reply(text) => {
                let raw = (text != written).then_some(written);
                reply.text = text;
                raw
            }
            Parsed::Invalid(_) => None,
        }
    }

    /// Store the step, the assistant message and its tool calls, and the run's totals, in one transaction. A call whose
    /// arguments did not parse is stored failed, with a result telling the model what was wrong. Out: the calls, in
    /// model order (the complete ones, then the bad ones).
    fn store_reply(
        &mut self,
        target: &Target,
        reply: &provider::Reply,
        message: &mut EntityValue,
        metadata: Option<&Json>,
    ) -> Result<Vec<StoredCall>, Error> {
        let facade = self.facade.clone();
        let run = self.run.clone();
        let step_seq = self.run_ref.step_seq;
        let now = now_millis();
        let class_of = |name: &str| {
            self.offered
                .iter()
                .find(|offered| offered.tool.spec().name == name)
                .map(|offered| offered.tool.spec().classification)
        };
        let mut wanted: Vec<(String, String, Json, Option<String>)> = reply
            .tool_calls
            .iter()
            .map(|call| (call.id.clone(), call.name.clone(), call.arguments.clone(), None))
            .collect();
        wanted.extend(reply.bad_tool_calls.iter().map(|call| {
            (
                call.id.clone(),
                call.name.clone(),
                json!({"raw": call.raw_arguments}),
                Some(call.error.clone()),
            )
        }));
        // the line the clients show of each call; one whose arguments did not parse has none
        let llm = crate::facade(&self.factory);
        let redact_keys = &llm.conf().content_log.redact_keys;
        let titles: Vec<Option<String>> = wanted
            .iter()
            .map(|(_, name, arguments, error)| {
                let offered = self.offered.iter().find(|offered| offered.tool.spec().name == *name);
                let tool = offered.map(|offered| offered.tool.as_ref());
                error
                    .is_none()
                    .then(|| tools::title::of_call(name, tool, arguments, redact_keys))?
            })
            .collect();
        let holder = self.sink.holder().clone();
        let (calls, bad) = in_cache_tx(&facade, || {
            // the run's row as the lease check locked it, updated at the end with the step's counts
            let mut row = held(&facade, &run.run_id, &holder, Hold::Lease)?;
            let mut step = facade.make_value("moqui.agent.AgentRunStep")?;
            step.set("agentRunId", Value::string(&run.run_id));
            step.set("stepSeq", Value::I64(step_seq));
            if let Some(call_id) = reply.call_ids.last() {
                step.set("callId", Value::string(call_id));
            }
            step.set("modelId", Value::string(&target.model.id));
            if let Some(from) = &target.fell_back_from {
                step.set("fellBackFromModelId", Value::string(from));
            }
            step.set("finishReason", Value::string(reply.finish.as_str()));
            for (field, value) in [
                ("inputTokens", reply.usage.input),
                ("cachedInputTokens", reply.usage.cached_input),
                ("cacheWriteTokens", reply.usage.cache_write),
                ("outputTokens", reply.usage.output),
                ("reasoningTokens", reply.usage.reasoning),
            ] {
                step.set(field, Value::I64(i64::try_from(value).unwrap_or(i64::MAX)));
            }
            if let Some(cost) = reply.cost {
                step.set("cost", Value::Decimal(cost));
            }
            step.set("toolCallCount", Value::I64(i64::try_from(wanted.len()).unwrap_or(0)));
            step.set("startedDate", stamp(now));
            step.set("endedDate", stamp(now));
            step.create(&facade)?;
            let mut parts = Vec::new();
            if !reply.text.is_empty() {
                parts.push(Part::text(&reply.text));
            }
            if !reply.reasoning.is_empty() {
                parts.push(Part {
                    kind: "AgpkReasoning",
                    text: Some(reply.reasoning.chars().take(2000).collect()),
                    ..Part::default()
                });
            }
            let mut calls = Vec::new();
            let mut bad = Vec::new();
            for ((provider_id, name, arguments, error), title) in wanted.iter().zip(&titles) {
                let mut row = facade.make_value(TOOL_CALL)?;
                row.set_sequenced_id_primary(&facade)?;
                let tool_call_id = text_of(&row, "toolCallId").unwrap_or_default();
                let class = class_of(name);
                let status = if error.is_some() { "AgtcFailed" } else { "AgtcPending" };
                row.set("providerCallId", Value::string(provider_id));
                row.set("agentRunId", Value::string(&run.run_id));
                row.set("stepSeq", Value::I64(step_seq));
                row.set("toolName", Value::string(name));
                if let Some(class) = class {
                    row.set("classificationEnumId", Value::string(class.enum_id()));
                }
                row.set("argumentsJson", Value::string(arguments.to_string()));
                row.set(
                    "argumentsHash",
                    Value::string(moqui_lib::json::canonical_sha256(arguments)),
                );
                // a bad call is closed with its result below
                row.set("statusId", Value::string("AgtcPending"));
                row.set("surfaceEnumId", Value::string(run.surface.enum_id()));
                row.set("userId", Value::string(&run.user_id));
                row.create(&facade)?;
                parts.push(Part {
                    kind: "AgpkToolCall",
                    data: Some(with_text(
                        json!({"id": provider_id, "name": name, "arguments": arguments}),
                        "title",
                        title.as_deref(),
                    )),
                    tool_call_id: Some(tool_call_id.clone()),
                    ..Part::default()
                });
                let stored = StoredCall {
                    tool_call_id,
                    provider_id: provider_id.clone(),
                    name: name.clone(),
                    arguments: arguments.clone(),
                    status: status.to_string(),
                    classification: class,
                };
                if let Some(error) = error {
                    bad.push((stored.clone(), error.clone()));
                }
                calls.push(stored);
            }
            // a call that ended with nothing (refused, failed, canceled) leaves its step but no message: an empty one
            // would go with every later request of the conversation, which a provider may refuse
            let raw = metadata.is_some_and(|metadata| metadata.get("raw").is_some());
            if !parts.is_empty() || reply.replay.is_some() || raw {
                append_message_as(
                    &facade,
                    &run.conversation_id,
                    Some(&run.run_id),
                    "assistant",
                    None,
                    None,
                    &parts,
                    metadata,
                    reply.replay.as_ref(),
                    Some(message.clone()),
                )?;
            }
            let add = |row: &EntityValue, field: &str, value: u64| {
                Value::I64(int_of(row, field).unwrap_or(0) + i64::try_from(value).unwrap_or(i64::MAX))
            };
            row.set("stepCount", Value::I64(step_seq));
            row.set("inputTokens", add(&row, "inputTokens", reply.usage.input));
            row.set(
                "cachedInputTokens",
                add(&row, "cachedInputTokens", reply.usage.cached_input),
            );
            row.set("outputTokens", add(&row, "outputTokens", reply.usage.output));
            let cost = crate::decimal_of(&row, "cost").unwrap_or_default() + reply.cost.unwrap_or_default();
            row.set("cost", Value::Decimal(cost));
            row.update(&facade)?;
            Ok((calls, bad))
        })?;
        let message_id = text_of(message, "agentMessageId");
        for (call, title) in calls.iter().zip(&titles) {
            let payload = json!({"toolCallId": call.tool_call_id, "messageId": message_id, "name": call.name,
                "arguments": call.arguments, "classification": call.classification.map(Classification::as_str)});
            self.sink
                .emit("tool.call", with_text(payload, "title", title.as_deref()));
            super::workers::does(&self.factory, &run, title.as_deref().unwrap_or(&call.name));
        }
        for (call, error) in &bad {
            let text = format!(
                "The arguments of this {} call are not a JSON object ({error}). Call it again with valid JSON arguments.",
                call.name
            );
            store_result(
                &facade,
                &run,
                call,
                &text,
                true,
                "AgtcFailed",
                &mut self.sink,
                Hold::Lease,
            )?;
        }
        Ok(calls)
    }

    /// Run the open calls in model order; consecutive READ calls run in parallel when the model allows it. A call left
    /// running by a node that stopped is `UnknownOutcome`: a READ runs again, anything else is reported to the model and
    /// not run. A paused call resumes with the first input for it.
    fn run_calls(&mut self, calls: &[StoredCall], inputs: &mut Vec<OpenInput>) -> Result<ToolsEnd, Error> {
        let facade = self.facade.clone();
        // the user may have changed it while the model wrote these calls
        self.mode = quietly(|| crate::approval::mode::of_run(&facade, &self.run))?;
        let who = identity()?;
        let mut index = 0;
        while index < calls.len() {
            if self.local.cancel.is_canceled() {
                return Ok(ToolsEnd::Canceled);
            }
            let call = &calls[index];
            let offered = self
                .offered
                .iter()
                .find(|offered| offered.tool.spec().name == call.name)
                .cloned();
            match call.status.as_str() {
                "AgtcRunning" | "AgtcUnknownOutcome" => {
                    // reported already, by a step that stopped before the model's next reply
                    if call.status == "AgtcUnknownOutcome" && quietly(|| has_result(&facade, &call.tool_call_id))? {
                        index += 1;
                        continue;
                    }
                    let read = offered
                        .as_ref()
                        .is_some_and(|offered| tools::runs_again(offered.tool.as_ref(), &call.arguments));
                    let approval = quietly(|| crate::approval::of_call(&facade, &self.run.run_id, &call.tool_call_id))?;
                    // a READ runs again; a write, or a read that holds a write for approval, never does
                    if !read || approval.is_some() {
                        self.close_stopped(call, approval.as_ref(), "the server working on it stopped")?;
                        index += 1;
                        continue;
                    }
                    quietly(|| {
                        set_call_status(
                            &facade,
                            &self.run.run_id,
                            self.sink.holder(),
                            &call.tool_call_id,
                            "AgtcUnknownOutcome",
                        )
                    })?;
                }
                "AgtcAwaiting" => {
                    let approval = quietly(|| crate::approval::of_call(&facade, &self.run.run_id, &call.tool_call_id))?;
                    let input = resume_input(inputs, approval.as_ref()).map(|at| inputs.remove(at));
                    let outcome = match (&offered, &input) {
                        (Some(offered), Some(input)) if self.take_input(call, input)? => {
                            // only what would run is refused: an approved call or another pause's answer; a
                            // rejection, an expiry or a hand-off goes on as it would, with its own answer
                            let would_run = approval
                                .as_ref()
                                .is_none_or(|view| view.status == crate::approval::ApprovalStatus::Approved);
                            // and the output of a wait, though its approval was carried out
                            if input.kind == "wait" && self.tool_off(&call.name) {
                                tools::format::ToolError::new(
                                    "tool_off",
                                    format!(
                                        "The user turned the tool {} off for agents in Assist settings while this call \
                                         waited, so what it came to is not read. Do not work around it; tell the user.",
                                        call.name
                                    ),
                                )
                                .outcome()
                            } else if would_run && self.tool_off(&call.name) {
                                self.refuse_off(call, offered, approval.as_ref())
                            } else {
                                let args = tools::repair::repair(&call.arguments, &offered.tool.spec().parameters).args;
                                self.invoke(call, offered, args, Some(&input.tool_input()))
                            }
                        }
                        (None, _) => ToolOutcome::Failed(format!("There is no tool named {} now.", call.name)),
                        _ => ToolOutcome::Failed("No answer came for this call.".to_string()),
                    };
                    let kept = keep_identity(&self.user, &who);
                    let pause = self.finish_call(call, outcome)?;
                    kept?;
                    if let Some(pause) = pause {
                        return self.pause(pause);
                    }
                    index += 1;
                    continue;
                }
                _ => {}
            }
            // a run of consecutive reads that may go together
            let mut batch = vec![index];
            if self.parallel > 1 {
                while batch.len() < self.parallel {
                    let next = index + batch.len();
                    let Some(candidate) = calls.get(next) else {
                        break;
                    };
                    let is_read = |call: &StoredCall| {
                        self.offered
                            .iter()
                            .find(|offered| offered.tool.spec().name == call.name)
                            .is_some_and(|offered| {
                                offered.tool.spec().classification.is_read() && !offered.tool.spec().may_pause
                            })
                    };
                    if candidate.status != "AgtcPending" || !is_read(call) || !is_read(candidate) {
                        break;
                    }
                    batch.push(next);
                }
            }
            let mut prepared = Vec::new();
            // each call of the batch counts against the caps as it is prepared, before any of them starts
            let mut planned: HashMap<String, u32> = HashMap::new();
            for at in &batch {
                let call = &calls[*at];
                match self.prepare(call, &planned) {
                    Ok((offered, args)) => {
                        *planned.entry(call.name.clone()).or_insert(0) += 1;
                        prepared.push((call.clone(), offered, args));
                    }
                    Err(text) => {
                        let text = self.repeated(call, &text).unwrap_or(text);
                        quietly(|| {
                            store_result(
                                &facade,
                                &self.run,
                                call,
                                &text,
                                true,
                                "AgtcFailed",
                                &mut self.sink,
                                Hold::Lease,
                            )
                        })?;
                    }
                }
            }
            index += batch.len();
            // a schema repair call of the batch's preparing
            self.settle_side()?;
            let outcomes = if prepared.len() > 1 {
                self.invoke_parallel(&prepared)?
            } else {
                let mut outcomes = Vec::new();
                for (call, offered, args) in &prepared {
                    self.start_call(call)?;
                    outcomes.push(self.invoke(call, offered, args.clone(), None));
                }
                outcomes
            };
            let kept = keep_identity(&self.user, &who);
            let mut paused = None;
            for ((call, _, _), outcome) in prepared.iter().zip(outcomes) {
                if let Some(pause) = self.finish_call(call, outcome)? {
                    paused.get_or_insert(pause);
                }
            }
            // what the calls came to is stored first; a user who cannot sign in again ends the run
            kept?;
            if let Some(pause) = paused {
                return self.pause(pause);
            }
            quietly(|| self.sink.flush_logged());
        }
        Ok(ToolsEnd::Continue)
    }

    /// Take the input a paused call resumes with and mark the call running, in one transaction (HL-040): a step that
    /// stops while the resumed call runs leaves it running, so the next holder reports its outcome as unknown and
    /// never takes another input for it. False when the input was taken meanwhile.
    fn take_input(&self, call: &StoredCall, input: &OpenInput) -> Result<bool, Error> {
        let facade = &self.facade;
        let holder = self.sink.holder();
        quietly(|| {
            in_tx(facade, || {
                held(facade, &self.run.run_id, holder, Hold::Lease)?;
                let taken = facade
                    .find(INPUT)?
                    .eq("inputId", Value::string(&input.input_id))
                    .condition(Condition::is_null("consumedDate"))
                    .for_update(true)
                    .disable_authz()
                    .update_all([("consumedDate".to_string(), stamp(now_millis()))])?;
                if taken == 0 {
                    return Ok(false);
                }
                facade
                    .find(TOOL_CALL)?
                    .eq("toolCallId", Value::string(&call.tool_call_id))
                    .for_update(true)
                    .disable_authz()
                    .update_all([("statusId".to_string(), Value::string("AgtcRunning"))])?;
                Ok(true)
            })
        })
    }

    /// Close a call that stopped while it ran (HL-040; `why`, as the model reads it: its step stopped, or the tool
    /// panicked): a write whose approval never began (Pending, Approved) did not run; any other may have taken effect
    /// and is an unknown outcome. Its approval closes with it ([`crate::approval::close_for_call`]), in the same
    /// transaction.
    fn close_stopped(
        &mut self,
        call: &StoredCall,
        approval: Option<&crate::approval::ApprovalView>,
        why: &str,
    ) -> Result<(), Error> {
        use crate::approval::ApprovalStatus;
        let began =
            approval.is_none_or(|view| !matches!(view.status, ApprovalStatus::Pending | ApprovalStatus::Approved));
        let (text, status) = if began {
            (
                unknown_outcome_text(&call.name, &format!("{why} before it finished")),
                "AgtcUnknownOutcome",
            )
        } else {
            (
                format!(
                    "This {} call did not run: {why} before the approved write began. Propose it again if it is \
                     still wanted.",
                    call.name
                ),
                "AgtcFailed",
            )
        };
        let facade = self.facade.clone();
        let run = self.run.clone();
        let sink = &mut self.sink;
        quietly(|| {
            in_tx(&facade, || {
                store_result(&facade, &run, call, &text, true, status, sink, Hold::Lease)?;
                crate::approval::close_for_call(&facade, sink, &run.run_id, &call.tool_call_id)
            })
        })
    }

    /// The checks before a call: the tool is offered, the run and the tool have calls left, the arguments fit.
    /// `planned` are the calls of the batch prepared before this one, by tool, not counted yet.
    fn prepare(&self, call: &StoredCall, planned: &HashMap<String, u32>) -> Result<(Offered, Json), String> {
        if self.tool_off(&call.name) {
            return Err(tools::tool_off(&call.name).to_text());
        }
        let Some(offered) = self
            .offered
            .iter()
            .find(|offered| offered.tool.spec().name == call.name)
        else {
            let names: Vec<&str> = self
                .offered
                .iter()
                .map(|offered| offered.tool.spec().name.as_str())
                .collect();
            let lazy = tools::lazy_names(&self.facade);
            return Err(tools::suggest::unknown_tool(&call.name, &names, &lazy).to_text());
        };
        let planned_total: u32 = planned.values().sum();
        let calls_so_far = self.budget.tool_calls + planned_total;
        if self.budget.caps.max_tool_calls.is_some_and(|max| calls_so_far >= max) {
            return Err("This run has used all of its tool calls.".to_string());
        }
        // past the run's turns an interactive run asks the user before its next step; this call waits for that
        if self.budget.turn_tool_calls.is_some_and(|max| calls_so_far >= max) {
            return Err(tools::format::ToolError::new(
                "budget",
                format!(
                    "This call is past the run's limit of {} turns. The user is asked whether to go on; when they do, \
                     call it again.",
                    self.budget.turn_tool_calls.unwrap_or_default()
                ),
            )
            .to_text());
        }
        // the model's own budget a run (plan 7.9: 12 for a small model; a standard one's follow the step cap)
        if calls_so_far >= self.model_tool_calls {
            return Err(tools::format::ToolError::new(
                "budget",
                format!(
                    "This turn has used its {} tool calls. Answer with what the results so far show, and say what is left.",
                    self.model_tool_calls
                ),
            )
            .to_text());
        }
        if let Some(limit) = offered.rule.calls_per_run {
            let so_far =
                self.per_tool.get(&call.name).copied().unwrap_or(0) + planned.get(&call.name).copied().unwrap_or(0);
            if so_far >= limit {
                return Err(format!(
                    "{} may be called {limit} times in a run, and it was.",
                    call.name
                ));
            }
        }
        // the arguments fitted to the schema first (plan 7.9); what is left over is reported with the result
        let schema = &offered.tool.spec().parameters;
        let repaired = tools::repair::repair(&call.arguments, schema);
        let Err(problem) = tools::schema::check_arguments(&repaired.args, schema) else {
            return Ok((offered.clone(), repaired.args));
        };
        // then, for a model with JSON-schema output, one schema-constrained repair call
        if let Some(args) = self.repair_with_model(call, schema, &repaired.args, &problem) {
            return Ok((offered.clone(), args));
        }
        Err(tools::format::ToolError::new(
            "arguments",
            format!(
                "The arguments of {} do not fit its schema: {problem}. Call it again with arguments that fit.",
                call.name
            ),
        )
        .ignored(repaired.ignored.clone())
        .to_text())
    }

    /// Whether the user turned `name` off for agents: when the conversation started, or since (on a drawer or terminal
    /// run).
    fn tool_off(&self, name: &str) -> bool {
        self.tools_off.contains(name) || self.withheld.as_ref().is_some_and(|held| held.tools.contains(name))
    }

    /// The schema-constrained repair of arguments the deterministic repair could not fit (plan 7.9, after Twenty): one
    /// call to the step's model with the tool's schema as the response schema, only when the model's `json-schema`
    /// verdict is yes. A reply that is prose, or does not fit either, is refused loudly in the log and gives `None`.
    fn repair_with_model(&self, call: &StoredCall, schema: &Json, args: &Json, problem: &str) -> Option<Json> {
        let target = self.target.as_ref()?;
        if schema.is_null() || target.model.behavior.no_side_calls {
            return None;
        }
        let verdicts = crate::registry::capabilities(&self.facade, &target.model.id).ok()?;
        if verdicts.get("json-schema").map(|verdict| verdict.verdict) != Some(crate::registry::Verdict::Yes) {
            return None;
        }
        let request = ModelRequest {
            system: vec![SCHEMA_REPAIR.to_string()],
            history: vec![Message::user(format!(
                "Tool: {}\nSchema: {schema}\nArguments: {args}\nProblem: {problem}",
                call.name
            ))],
            reasoning: Some(crate::conf::ReasoningLevel::None),
            max_output: Some(1024),
            response_schema: Some(provider::ResponseSchema {
                name: "arguments".to_string(),
                schema: schema.clone(),
                strict: false,
            }),
            ..ModelRequest::default()
        };
        let llm = crate::facade(&self.factory);
        let mut options = self.side_options(&llm, Duration::from_secs(60));
        let reply = provider::call(target, &request, &mut options);
        moqui_lib::sync::lock(&self.side).add(&reply);
        if reply.finish != Finish::Stop {
            tracing::warn!(
                "the schema repair of {} in agent run {} ended {}",
                call.name,
                self.run.run_id,
                reply.finish.as_str()
            );
            return None;
        }
        let fixed = match provider::reply_json(&reply.text) {
            Ok(fixed) => fixed,
            Err(why) => {
                // structure was asked for: prose is a failure, never an argument
                tracing::error!(
                    "the schema repair of {} in agent run {} answered prose, not the arguments: {why}",
                    call.name,
                    self.run.run_id
                );
                return None;
            }
        };
        let fixed = tools::repair::repair(&fixed, schema).args;
        match tools::schema::check_arguments(&fixed, schema) {
            Ok(()) => {
                tracing::info!(
                    "the arguments of {} in agent run {} were fitted by a repair call",
                    call.name,
                    self.run.run_id
                );
                Some(fixed)
            }
            Err(still) => {
                tracing::error!(
                    "the schema repair of {} in agent run {} still does not fit: {still}",
                    call.name,
                    self.run.run_id
                );
                None
            }
        }
    }

    /// A failure that this run's same call (the tool and the hash of its arguments) already had: the `repeated` error
    /// (plan 7.9), so a small model stops trying it.
    fn repeated(&self, call: &StoredCall, text: &str) -> Option<String> {
        let hash = moqui_lib::json::canonical_sha256(&call.arguments);
        let summary: String = text.chars().take(SUMMARY_CAP).collect();
        let earlier = quietly(|| {
            self.facade
                .find(TOOL_CALL)?
                .eq("agentRunId", Value::string(&self.run.run_id))
                .eq("toolName", Value::string(&call.name))
                .eq("argumentsHash", Value::string(&hash))
                .eq("statusId", Value::string("AgtcFailed"))
                .disable_authz()
                .list()
        })
        .ok()?;
        let same = earlier.values().iter().any(|row| {
            text_of(row, "toolCallId").as_deref() != Some(call.tool_call_id.as_str())
                && text_of(row, "resultSummary").as_deref() == Some(summary.trim())
        });
        same.then(|| {
            let first = text.lines().next().unwrap_or(text);
            tools::format::ToolError::new(
                "repeated",
                format!(
                    "This {} call failed the same way before. Do not call it again with these arguments: tell the user \
                     what failed, or try another way.",
                    call.name
                ),
            )
            .hint(first.chars().take(300).collect::<String>())
            .to_text()
        })
    }

    /// Mark a call running and count it.
    fn start_call(&mut self, call: &StoredCall) -> Result<(), Error> {
        let facade = self.facade.clone();
        let run_id = self.run.run_id.clone();
        quietly(|| {
            in_tx(&facade, || {
                set_call_status(
                    &facade,
                    &self.run.run_id,
                    self.sink.holder(),
                    &call.tool_call_id,
                    "AgtcRunning",
                )?;
                let Some(mut row) = facade
                    .find(RUN)?
                    .eq("agentRunId", Value::string(&run_id))
                    .for_update(true)
                    .disable_authz()
                    .one()?
                else {
                    return Ok(());
                };
                row.set(
                    "toolCallCount",
                    Value::I64(int_of(&row, "toolCallCount").unwrap_or(0) + 1),
                );
                row.update(&facade)
            })
        })?;
        self.budget.tool_calls += 1;
        *self.per_tool.entry(call.name.clone()).or_insert(0) += 1;
        Ok(())
    }

    /// How a call of `offered` is approved: the policy's rule for a write of it (a READ tool is judged as a WRITE for the
    /// writes it holds for approval) and its approval mode, whether someone can be asked, and the conf's time to live.
    fn approvals(&self, offered: &Offered, can_ask: bool) -> Approvals<'static> {
        let spec = offered.tool.spec();
        let write_rule = if spec.classification.is_read() {
            self.policy.rule_as(&spec.name, Classification::Write)
        } else {
            offered.rule
        };
        Approvals::new(write_rule.mode, can_ask)
            .with_write_rule(write_rule)
            .with_turned_off(self.tool_off(&spec.name))
            .with_run_mode(self.mode)
            .with_ttl_minutes(crate::facade(&self.factory).conf().limits.approval_ttl_minutes)
    }

    /// Call (or resume) one tool on this thread, a READ under the read fence.
    fn invoke(&mut self, call: &StoredCall, offered: &Offered, args: Json, input: Option<&ToolInput>) -> ToolOutcome {
        self.in_context(call, offered, |ctx| invoke(offered.tool.as_ref(), ctx, args, input))
    }

    /// A resumed call of a tool the user turned off for agents since it paused (`tool_off`): nothing runs, and its
    /// approval, when the user approved it, fails (through Executing) so its card says so.
    fn refuse_off(
        &mut self,
        call: &StoredCall,
        offered: &Offered,
        approval: Option<&crate::approval::ApprovalView>,
    ) -> ToolOutcome {
        let refusal = tools::tool_off(&call.name);
        if let Some(view) = approval {
            self.in_context(call, offered, |mut ctx| {
                if let Ok(grant) = crate::approval::begin(&mut ctx, &view.approval_id, &view.args) {
                    let why = json!({"error": refusal.instruction});
                    crate::approval::finish(&mut ctx, &grant.approval_id, false, &why);
                }
            });
        }
        refusal.outcome()
    }

    /// `body` with the context of a call of `offered`.
    fn in_context<R>(&mut self, call: &StoredCall, offered: &Offered, body: impl FnOnce(TurnContext<'_>) -> R) -> R {
        let reference = call.reference();
        let can_ask = self.run.caps.has(caps::APPROVAL_INLINE) || self.run.caps.has(caps::APPROVAL_LINK);
        let approvals = self.approvals(offered, can_ask);
        self.budget = self.budget_now();
        let ctx = TurnContext {
            run: Some(&self.run_ref),
            user: &self.user,
            agent: &self.agent,
            surface: self.run.surface,
            caps: &self.run.caps,
            budget: &mut self.budget,
            cancel: &self.local.cancel,
            events: &mut self.sink,
            screen: self.screen.as_mut(),
            approvals,
            spill: Spill {
                result_cap: self.result_cap,
                list_limit: self.list_limit,
                run_id: Some(&self.run_ref.run_id),
                tool_call_id: &call.tool_call_id,
            },
            call: &reference,
        };
        body(ctx)
    }

    /// Independent reads, each on a thread of its own in a context logged in as the user; their events and spending
    /// join this step's in model order.
    fn invoke_parallel(&mut self, prepared: &[(StoredCall, Offered, Json)]) -> Result<Vec<ToolOutcome>, Error> {
        for (call, _, _) in prepared {
            self.start_call(call)?;
        }
        let this = &*self;
        let can_ask = this.run.caps.has(caps::APPROVAL_INLINE) || this.run.caps.has(caps::APPROVAL_LINK);
        // the step's mark of a run over a mesh, kept in each tool call's own context
        let mesh_session = ExecutionContext::with_current(ExecutionContext::mesh_origin).flatten();
        let results: Vec<(ToolOutcome, EventSink, Budget)> = std::thread::scope(|scope| {
            let handles: Vec<_> = prepared
                .iter()
                .map(|(call, offered, args)| {
                    let mut sink = this.sink.detached();
                    let mut budget = this.budget_now();
                    let args = args.clone();
                    let mesh_session = mesh_session.clone();
                    scope.spawn(framework_thread(move || {
                        let context = this.factory.new_context();
                        let _entered = context.enter();
                        let outcome = match login(&this.user) {
                            Ok(()) => {
                                context.set_agent_origin(Some(AgentOrigin {
                                    mesh_session: mesh_session.clone(),
                                    floor_scope: this.run.narrow_scope.clone(),
                                    agent_id: this.agent.agent_id.clone(),
                                    run_id: Some(this.run_ref.run_id.clone()),
                                    withheld: this.withheld.clone(),
                                }));
                                let reference = call.reference();
                                let ctx = TurnContext {
                                    run: Some(&this.run_ref),
                                    user: &this.user,
                                    agent: &this.agent,
                                    surface: this.run.surface,
                                    caps: &this.run.caps,
                                    budget: &mut budget,
                                    cancel: &this.local.cancel,
                                    events: &mut sink,
                                    screen: None,
                                    approvals: this.approvals(offered, can_ask),
                                    spill: Spill {
                                        result_cap: this.result_cap,
                                        list_limit: this.list_limit,
                                        run_id: Some(&this.run_ref.run_id),
                                        tool_call_id: &call.tool_call_id,
                                    },
                                    call: &reference,
                                };
                                invoke(offered.tool.as_ref(), ctx, args, None)
                            }
                            Err(error) => ToolOutcome::Failed(format!("the tool could not run as the user: {error}")),
                        };
                        moqui_core::entity::fence::clear();
                        (outcome, sink, budget)
                    }))
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| {
                    handle.join().unwrap_or_else(|_| {
                        (
                            ToolOutcome::Failed("the tool failed unexpectedly".to_string()),
                            this.sink.detached(),
                            this.budget.clone(),
                        )
                    })
                })
                .collect()
        });
        let base_tokens = self.budget.tool_tokens;
        let base_cost = self.budget.tool_cost;
        let mut outcomes = Vec::with_capacity(results.len());
        for (outcome, sink, budget) in results {
            self.sink.absorb(sink);
            self.budget.tool_tokens += budget.tool_tokens.saturating_sub(base_tokens);
            self.budget.tool_cost += budget.tool_cost - base_cost;
            outcomes.push(outcome);
        }
        Ok(outcomes)
    }

    /// Store what a call came to; a pause is given back for the caller to make.
    fn finish_call(&mut self, call: &StoredCall, outcome: ToolOutcome) -> Result<Option<tools::Pause>, Error> {
        // a tool that panicked may have taken effect: a write, or a read whose held write has an approval, is closed
        // as a step that stopped inside it is, never reported as failed (HL-040)
        if matches!(&outcome, ToolOutcome::Failed(text) if text == TOOL_PANICKED) {
            let read = self
                .offered
                .iter()
                .find(|offered| offered.tool.spec().name == call.name)
                .is_some_and(|offered| tools::runs_again(offered.tool.as_ref(), &call.arguments));
            let approval = quietly(|| crate::approval::of_call(&self.facade, &self.run.run_id, &call.tool_call_id))?;
            if !read || approval.is_some() {
                self.close_stopped(call, approval.as_ref(), "the tool failed")?;
                return Ok(None);
            }
        }
        let facade = self.facade.clone();
        let run = self.run.clone();
        let spill = Spill {
            result_cap: self.result_cap,
            list_limit: self.list_limit,
            run_id: Some(&run.run_id),
            tool_call_id: &call.tool_call_id,
        };
        // the arguments the repair left out, said after the result
        let ignored = self
            .offered
            .iter()
            .find(|offered| offered.tool.spec().name == call.name)
            .map(|offered| tools::repair::repair(&call.arguments, &offered.tool.spec().parameters).ignored)
            .unwrap_or_default();
        let note = if ignored.is_empty() {
            String::new()
        } else {
            format!("\nignored: {} (not arguments of {})", ignored.join(", "), call.name)
        };
        match outcome {
            ToolOutcome::Done(mut result) => {
                let document = self
                    .local
                    .documents
                    .keep(&mut result, &call.provider_id, &call.tool_call_id);
                // outside the read fence: an over-cap result is stored as the call's artifact, with the result
                // (a page of an artifact is never stored as another: it fits the cap, else it is cut)
                let (text, artifact) = if document || call.name == "data" && call.arguments.get("artifact").is_some() {
                    (spill.fit(&result.text), None)
                } else {
                    spill.finish(&result.text)
                };
                // and its images, which a read tool could not store itself
                let place = crate::images::store::Place {
                    user_id: &run.user_id,
                    conversation_id: Some(&run.conversation_id),
                    run_id: Some(&run.run_id),
                };
                let (images, unkept) =
                    crate::images::store::keep(self.factory.resource(), &facade, &place, result.images);
                // A document receipt is structured JSON, also consumed by the client's citation links.
                let mut text = if document { text } else { text + &unkept + &note };
                if let Some(told) = &result.told {
                    text.push('\n');
                    text.push_str(&told.text);
                }
                let llm = crate::facade(&self.factory);
                let redact_keys = &llm.conf().content_log.redact_keys;
                let brief = result.brief.and_then(|brief| tools::live::brief(&brief, redact_keys));
                quietly(|| {
                    store_result_with(
                        &facade,
                        &run,
                        call,
                        &text,
                        brief.as_deref(),
                        &images,
                        false,
                        "AgtcDone",
                        &mut self.sink,
                        Hold::Lease,
                        artifact.as_ref(),
                        result.told.as_ref().map(|told| &told.mark),
                    )
                })?;
                Ok(None)
            }
            ToolOutcome::Failed(text) => {
                // an error that teaches is JSON, stored as it is
                let text = if tools::format::is_error_json(&text) {
                    spill.fit(&text)
                } else {
                    spill.fit(&format!("Error: {text}"))
                } + &note;
                let text = self.repeated(call, &text).unwrap_or(text);
                quietly(|| {
                    store_result(
                        &facade,
                        &run,
                        call,
                        &text,
                        true,
                        "AgtcFailed",
                        &mut self.sink,
                        Hold::Lease,
                    )
                })?;
                Ok(None)
            }
            ToolOutcome::Pause(pause) => {
                quietly(|| {
                    set_call_status(
                        &facade,
                        &self.run.run_id,
                        self.sink.holder(),
                        &call.tool_call_id,
                        "AgtcAwaiting",
                    )
                })?;
                Ok(Some(pause))
            }
        }
    }

    /// Pause the run for a tool: it gives up its lease and its worker; the calls after the paused one wait.
    fn pause(&mut self, pause: tools::Pause) -> Result<ToolsEnd, Error> {
        let facade = self.facade.clone();
        let run_id = self.run.run_id.clone();
        // a question to the user's page goes out after the state it pauses the run in ([`transition`])
        if let Some((event_type, payload)) = pause.event.as_ref().filter(|_| pause.kind != tools::PauseKind::Page) {
            self.sink.emit(event_type, payload.clone());
        }
        let to = crate::approval::pause_state(pause.kind, self.run.surface);
        let waits_on = pause.kind.goes_on_alone().then(|| pause.reference.clone());
        quietly(|| {
            transition(
                &facade,
                &mut self.sink,
                &run_id,
                to,
                &Change {
                    pause: Some(pause),
                    ..Change::default()
                },
            )
        })?;
        super::engine(&self.factory).forget_if(&run_id, &self.local);
        if let Some(reference) = waits_on {
            super::waits::arm(&self.factory, &run_id, &reference);
        }
        Ok(ToolsEnd::Paused)
    }
}

/// The request of a call from the conversation's frozen prefix and its history as compaction left it.
fn request_from(
    frozen: &prompt::FrozenPrefix,
    history: &window::History,
    target: &Target,
    conversation_id: &str,
) -> ModelRequest {
    let (messages, tail) = history.messages();
    let mut request = frozen.request(messages, tail, Some(conversation_id));
    request.reasoning = Some(target.reasoning);
    request
}

/// The tokens of `request`: the provider's count of the newest reply's request plus the characters added since, by the
/// model's calibration (plan 7.8), with the tokens of its images.
fn estimate(request: &ModelRequest, history: &window::History, target: &Target) -> u64 {
    let chars = crate::tokens::RequestChars::sent(request, target).total();
    crate::tokens::Estimator::for_model(&target.model).since(history.anchor, chars)
        + ImageRule::of(target).of_request(request)
}

/// The share of `input` read from the cache, when there was input.
fn cache_ratio(cached: u64, input: u64) -> Option<f64> {
    (input > 0).then(|| ((cached.min(input) as f64 / input as f64) * 1000.0).round() / 1000.0)
}

/// The `compaction` event of a compaction.
fn compaction_event(step_seq: i64, outcome: &window::Outcome) -> Json {
    json!({"stepSeq": step_seq, "stages": outcome.stages, "beforeTokens": outcome.before, "afterTokens": outcome.after,
        "images": outcome.images, "digested": outcome.digested, "summarized": outcome.summarized,
        "summaryFallback": outcome.summary_fallback, "full": outcome.full})
}

/// What a compaction needs of the step, borrowed apart from its event sink (which streams the call meanwhile).
struct Compactor<'a> {
    factory: &'a Arc<ExecutionContextFactory>,
    facade: &'a EntityFacade,
    run_id: &'a str,
    conversation_id: &'a str,
    user_id: &'a str,
    step_seq: i64,
    holder: &'a Holder,
    cancel: &'a provider::CancelToken,
    side: &'a std::sync::Mutex<SideSpend>,
    /// What a summary may use ([`Turn::room`]).
    room: Option<provider::Room>,
    notes: super::mode_note::ModeNotes<'a>,
    screens: super::screen_note::ScreenNotes<'a>,
}

/// Why a conversation is compacted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum How {
    /// Its request is over the window's high watermark ([`window::compact`] to the low one).
    Watermark,
    /// The provider said it overflowed: one stage at least, at once.
    Overflow,
    /// Its user asked ([`window::summarize_now`]): the earlier turns summarized, whatever the watermark.
    Asked,
}

impl Compactor<'_> {
    /// Take the conversation's `summarizeNext` (the drawer's Summarize earlier messages), clearing it while this node
    /// holds the run's lease, so one request is one compaction.
    fn take_summarize_request(&self) -> Result<bool, Error> {
        quietly(|| {
            in_tx(self.facade, || {
                held(self.facade, self.run_id, self.holder, Hold::Lease)?;
                let Some(mut row) = self
                    .facade
                    .find(super::CONVERSATION)?
                    .eq("conversationId", Value::string(self.conversation_id))
                    .for_update(true)
                    .disable_authz()
                    .one()?
                else {
                    return Ok(false);
                };
                if text_of(&row, "summarizeNext").as_deref() != Some("Y") {
                    return Ok(false);
                }
                row.set("summarizeNext", Value::Null);
                row.update(self.facade)?;
                Ok(true)
            })
        })
    }

    /// Compact `history` for `request` within `window` ([`window::compact`], or [`window::summarize_now`] when its user
    /// asked), the summary on the agent's model, and store what changed while this node holds the run's lease.
    fn run(
        &self,
        target: &Target,
        request: &ModelRequest,
        history: &mut window::History,
        window: &Window,
        how: How,
    ) -> Result<window::Outcome, Error> {
        let chars = crate::tokens::RequestChars::sent(request, target);
        // the conversation's own ratio when the provider counted a request of it without images, else the model's
        // calibration
        let chars_per_token = match history.anchor {
            Some((tokens, at)) if tokens > 0 && at > 0 && !history.anchor_has_images => at as f64 / tokens as f64,
            _ => crate::tokens::Estimator::for_model(&target.model).k,
        };
        let budget = window::Budget {
            fixed_chars: chars.system + chars.tools,
            chars_per_token,
            window: *window,
            images: ImageRule::of(target),
        };
        let prompt = PromptTexts::of(self.factory).summary;
        let mut summarize = |input: &window::SummaryInput| self.summarize(target, &prompt, input);
        let outcome = match how {
            How::Asked => window::summarize_now(history, &budget, &mut summarize),
            How::Watermark | How::Overflow => window::compact(history, &budget, how == How::Overflow, &mut summarize),
        };
        if outcome.changed() {
            self.store(history)?;
            self.notes.after_compaction(history)?;
            self.screens.after_compaction(history, self.notes.run, self.holder)?;
            history.anchor = None;
            tracing::info!(
                "agent run {} compacted its conversation {} ({}): about {} to {} tokens",
                self.run_id,
                self.conversation_id,
                outcome.stages.join(", "),
                outcome.before,
                outcome.after
            );
        }
        Ok(outcome)
    }

    /// Read the images of `request` for `target`, and keep the rule that a model gets an image with the same bytes in
    /// every call ([`steady`]): what changed since its last reply (the model's side or its sight, a file that is gone)
    /// is stored, with the reasoning after it stripped, and `request` is made again. Images that cannot be read for
    /// now are left to the call, which tries again.
    fn settle_images(
        &self,
        target: &Target,
        frozen: &prompt::FrozenPrefix,
        history: &mut window::History,
        request: &mut ModelRequest,
    ) -> Result<(), Error> {
        if !send::unresolved(request) {
            return Ok(());
        }
        let (pictures, lost) = match send::resolve(request, target, Some(self.facade)) {
            Ok((pictures, lost)) => (Some(pictures), lost),
            Err(error) => {
                tracing::warn!(
                    "the images of agent run {} are read again by its call: {error}",
                    self.run_id
                );
                (None, Vec::new())
            }
        };
        if steady::settle(history, target, &lost) {
            self.store(history)?;
            *request = request_from(frozen, history, target, self.conversation_id);
        }
        request.pictures = pictures;
        Ok(())
    }

    /// Store what changed in `history`, while this node holds the run's lease.
    fn store(&self, history: &mut window::History) -> Result<(), Error> {
        quietly(|| {
            in_tx(self.facade, || {
                held(self.facade, self.run_id, self.holder, Hold::Lease)?;
                window::persist(self.facade, self.conversation_id, history)
            })
        })?;
        for entry in &mut history.entries {
            entry.dirty = false;
        }
        Ok(())
    }

    /// The summary of older turns on the agent's model (answered question 9); `None` when the call does not answer, so
    /// the deterministic one is used.
    fn summarize(&self, target: &Target, prompt: &str, input: &window::SummaryInput) -> Option<String> {
        if prompt.is_empty() || target.model.behavior.no_side_calls {
            return None;
        }
        let llm = crate::facade(self.factory);
        let request = window::summary_request(prompt, input);
        let mut options = CallOptions::new(CallSource::Agent);
        options.user_id = Some(self.user_id.to_string());
        options.run_id = Some(self.run_id.to_string());
        options.step_seq = Some(self.step_seq);
        options.cancel = self.cancel.clone();
        options.deadline = Some(Instant::now() + Duration::from_secs(120));
        options.length_retry = false;
        options.quota = Some("agent");
        options.room = self.room;
        options.recorder = Some(Recorder {
            llm: &llm,
            facade: self.facade,
        });
        let reply = provider::call(target, &request, &mut options);
        moqui_lib::sync::lock(self.side).add(&reply);
        match reply.finish {
            Finish::Stop | Finish::Length if !reply.text.trim().is_empty() => Some(reply.text),
            other => {
                tracing::warn!(
                    "the compaction summary of agent run {} did not come from the model ({}), so the deterministic one is used",
                    self.run_id,
                    other.as_str()
                );
                None
            }
        }
    }
}

/// Call (or resume) a tool: a READ under the read fence, so a write it tries fails and the model is told so; a panic
/// is a failure.
pub(crate) fn invoke(
    tool: &dyn AgentTool,
    mut ctx: TurnContext<'_>,
    args: Json,
    input: Option<&ToolInput>,
) -> ToolOutcome {
    let name = tool.spec().name.clone();
    let fenced = tool.spec().classification.is_read();
    let guard = fenced.then(|| fence::enter(format!("tool {name}")));
    // whatever the tool runs: a remote call of its own, a service's, a screen's
    let _kept_in = super::wall::shut(&ctx).then(fence::keep_in);
    if let Some(refused) = super::wall::refuse_out(&mut ctx, tool, input) {
        return refused;
    }
    let mut asked = |ctx: &mut TurnContext<'_>, args: Json| {
        catch_unwind(AssertUnwindSafe(|| tool.call(ctx, args))).unwrap_or_else(|_| {
            tracing::error!("agent tool {name} panicked");
            ToolOutcome::Failed(TOOL_PANICKED.to_string())
        })
    };
    if let Some(outcome) = crate::private::outside(&mut ctx, tool, &args, input, &mut asked) {
        return outcome;
    }
    let outcome = catch_unwind(AssertUnwindSafe(|| match input {
        Some(input) => tool.resume(&mut ctx, args, input),
        None => {
            if let Some(refused) = crate::approval::mode::before(&ctx, tool) {
                return refused;
            }
            let outcome = tool.call(&mut ctx, args);
            crate::approval::mode::settle(&mut ctx, outcome)
        }
    }))
    .unwrap_or_else(|_| {
        tracing::error!("agent tool {name} panicked");
        ToolOutcome::Failed(TOOL_PANICKED.to_string())
    });
    if let Some(guard) = guard {
        let violations = guard.violations();
        if !violations.is_empty() {
            let tried: Vec<String> = violations.iter().map(fence::Violation::describe).collect();
            tracing::error!("agent tool {name} is a read tool but tried {}", tried.join(", "));
            return ToolOutcome::Failed(format!(
                "{name} is a read tool, but it tried {}, which a read tool may not do; nothing was changed.",
                tried.join(", ")
            ));
        }
    }
    outcome
}
