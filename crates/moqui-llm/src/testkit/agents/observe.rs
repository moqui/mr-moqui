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

//! What a run did, read back from its rows once it settled: the model's replies (its steps and assistant messages:
//! text, tool calls, finish, usage), the tool calls with their full results (the tool messages' parts), the writes
//! held for approval (the run's `AgentApproval` rows, with what became of each), the questions asked, the
//! compactions, the answer and its invented references (`AgentRun.resultJson`), and the conversation's screen state.

use std::collections::{BTreeMap, HashMap};

use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde::Serialize;
use serde_json::{json, Value as Json};

use super::metrics::ModelSpend;
use crate::run::{events, load_run, quietly, spend, RunRow, RunState};
use crate::screen::ScreenState;
use crate::tools::{self, Classification};
use crate::{int_of, text_of};
use moqui_core::entity::EntityFacade;

/// One model reply: the text, the tool calls as the model wrote them, the finish and the usage of its step.
#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelReply {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub tool_calls: Vec<ReplyCall>,
    #[serde(default)]
    pub finish: String,
    #[serde(default)]
    pub usage: Usage,
    /// JSON tool mode: the text the model wrote, which a replay plays (its calls and answer are read from it again).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
    /// In a recording: the model of a replay takes this many milliseconds to begin it, as a hand-written one asks for where
    /// workers are to be at work at the same time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u64>,
}

/// A tool call of a reply: the provider's id, the tool, and its arguments; `raw` holds the text of arguments that did
/// not parse.
#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct ReplyCall {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: Json,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub input: u64,
    #[serde(default)]
    pub cached: u64,
    #[serde(default)]
    pub output: u64,
}

impl Usage {
    pub fn add(&mut self, other: &Usage) {
        self.input += other.input;
        self.cached += other.cached;
        self.output += other.output;
    }
}

/// A tool call and what it answered.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CallSeen {
    pub tool: String,
    pub arguments: Json,
    /// done, failed, denied, unknown-outcome, pending.
    pub status: String,
    pub result: String,
    /// The call failed or its result is an error (`{"error":…`, `--- error …`).
    pub error: bool,
    /// read, write, destructive or external; empty for a tool not offered.
    pub classification: String,
    /// The arguments were repaired (a value converted, a name renamed, an argument dropped).
    pub repaired: bool,
}

/// A write held for the user's approval: an approval the run asked for.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct HeldWrite {
    pub tool: String,
    /// The screen transition, or the service or tool target.
    pub transition: String,
    /// The summary and the changes, `Label: current → proposed`.
    pub text: String,
    /// What became of it: pending, executed, rejected, handed-off, expired, conflict, failed.
    pub status: String,
    /// How it was decided: drawer, policy ...
    pub channel: String,
}

/// A run of the turn: the agent's own, or a worker's.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSeen {
    pub run_id: String,
    pub agent_id: String,
    pub state: String,
    /// Milliseconds since the epoch.
    pub started: Option<i64>,
    pub ended: Option<i64>,
    pub steps: Vec<StepSeen>,
    /// How a worker's task begins, as its manager wrote it.
    pub task: String,
    /// A worker's answer.
    pub answer: String,
    /// The tool calls of a worker's run; the agent's own are the turn's.
    pub calls: Vec<CallSeen>,
    /// The tokens that the model read and wrote in the run.
    pub tokens: u64,
    /// A worker's replies, for the transcript.
    #[serde(skip)]
    pub replies: Vec<ModelReply>,
}

/// The model of a step, and the one it answered in place of.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepSeen {
    pub model_id: String,
    pub fell_back_from: Option<String>,
}

/// One turn: a user message and the run that answered it.
#[derive(Clone, Debug, Default, Serialize)]
pub struct TurnSeen {
    pub say: String,
    pub run_id: String,
    pub state: String,
    pub answer: String,
    pub invented: Vec<String>,
    pub error: Option<String>,
    #[serde(skip)]
    pub replies: Vec<ModelReply>,
    pub calls: Vec<CallSeen>,
    pub held: Vec<HeldWrite>,
    pub questions: Vec<Json>,
    pub screen: Option<ScreenState>,
    #[serde(skip)]
    pub compactions: u32,
    /// What every model call of the run spent, its side calls (the intent hint, a summary, a schema repair) and its
    /// workers' among them ([`crate::run::spend`]).
    #[serde(skip)]
    pub spent: Usage,
    /// What those calls cost at the models' prices, in their currency.
    #[serde(skip)]
    pub cost: f64,
    /// The run and then its workers', each with the model of each of its steps.
    pub runs: Vec<RunSeen>,
    /// The same by model id.
    pub models: BTreeMap<String, ModelSpend>,
    /// The system text of the conversation's frozen prefix, in characters (on the last turn).
    #[serde(skip)]
    pub prefix_chars: u64,
    #[serde(skip)]
    pub wall_ms: u64,
}

impl TurnSeen {
    /// The turn as the checks read it.
    pub fn to_check(&self) -> Json {
        let screen = self.screen.as_ref().map_or(Json::Null, |screen| {
            json!({"path": screen.path, "parameters": screen.parameters, "values": screen.values, "url": screen.url()})
        });
        json!({
            "say": self.say,
            "runId": self.run_id,
            "compactions": self.compactions,
            "state": self.state,
            "answer": self.answer,
            "invented": self.invented,
            "error": self.error,
            "calls": self.calls,
            "held": self.held,
            "questions": self.questions,
            "models": self.models,
            "runs": self.runs,
            "screen": screen,
        })
    }
}

/// A run state's name, as the checks and the transcript write it: Completed, Failed, InputRequired …
pub fn state_name(state: RunState) -> String {
    format!("{state:?}")
}

/// Read the turn's run back. `say` is the user's message.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn observe(facade: &EntityFacade, conversation_id: &str, run_id: &str, say: &str) -> Result<TurnSeen, Error> {
    quietly(|| observe_quietly(facade, conversation_id, run_id, say))
}

/// The run `run_id` and its workers' runs, in the order they were made.
fn runs_of(facade: &EntityFacade, run_id: &str) -> Result<Vec<RunSeen>, Error> {
    let rows = |field: &str| {
        facade
            .find("moqui.agent.AgentRun")?
            .eq(field, Value::string(run_id))
            .order_by("submittedDate", false)
            .order_by("agentRunId", false)
            .disable_authz()
            .list()
    };
    let (own, workers) = (rows("agentRunId")?, rows("parentRunId")?);
    own.values()
        .iter()
        .chain(workers.values())
        .map(|row| {
            let run = RunRow::of(row);
            let steps = facade
                .find("moqui.agent.AgentRunStep")?
                .eq("agentRunId", Value::string(&run.run_id))
                .order_by("stepSeq", false)
                .disable_authz()
                .list()?;
            let millis = |field: &str| row.get(field).and_then(crate::millis_of);
            let (replies, calls, _) = if run.run_id == run_id {
                Default::default()
            } else {
                said(facade, &run.run_id)?
            };
            Ok(RunSeen {
                state: state_name(run.state),
                started: millis("startedDate").or_else(|| millis("submittedDate")),
                ended: millis("endedDate"),
                steps: steps
                    .values()
                    .iter()
                    .map(|step| StepSeen {
                        model_id: text_of(step, "modelId").unwrap_or_default(),
                        fell_back_from: text_of(step, "fellBackFromModelId"),
                    })
                    .collect(),
                run_id: run.run_id,
                agent_id: run.agent_id,
                tokens: run.input_tokens + run.output_tokens,
                task: task_of(facade, &run.conversation_id)?,
                answer: text_of(row, "resultJson")
                    .and_then(|text| serde_json::from_str::<Json>(&text).ok())
                    .and_then(|result| Some(result.get("text")?.as_str()?.to_string()))
                    .unwrap_or_default(),
                replies,
                calls,
            })
        })
        .collect()
}

/// The characters of a task that tell it from another.
const TASK_CHARS: usize = 200;

/// How the task begins that the worker's conversation `conversation_id` was made for; empty for one that is no worker's.
fn task_of(facade: &EntityFacade, conversation_id: &str) -> Result<String, Error> {
    let row = facade
        .find("moqui.agent.AgentDelegatedTask")?
        .eq("childConversationId", Value::string(conversation_id))
        .disable_authz()
        .one()?;
    let task = row.and_then(|row| text_of(&row, "task")).unwrap_or_default();
    Ok(task.chars().take(TASK_CHARS).collect())
}

/// The replies of the run's model and the tool calls it made, in their order, and the tool of each call by its id.
#[allow(clippy::type_complexity)]
fn said(
    facade: &EntityFacade,
    run_id: &str,
) -> Result<(Vec<ModelReply>, Vec<CallSeen>, BTreeMap<String, String>), Error> {
    let (mut replies, mut seen) = (Vec::new(), Vec::new());
    // the steps, for the finish and usage of each reply
    let steps = facade
        .find("moqui.agent.AgentRunStep")?
        .eq("agentRunId", Value::string(run_id))
        .order_by("stepSeq", false)
        .disable_authz()
        .list()?;
    // in step order, as the replies are
    let step_info: Vec<(String, Usage)> = steps
        .values()
        .iter()
        .map(|row| {
            let count = |field: &str| int_of(row, field).and_then(|n| u64::try_from(n).ok()).unwrap_or(0);
            (
                text_of(row, "finishReason").unwrap_or_default(),
                Usage {
                    input: count("inputTokens"),
                    cached: count("cachedInputTokens"),
                    output: count("outputTokens"),
                },
            )
        })
        .collect();

    // the messages of the run and their parts
    let messages = facade
        .find("moqui.agent.AgentMessage")?
        .eq("agentRunId", Value::string(run_id))
        .order_by("messageSeq", false)
        .disable_authz()
        .list()?;
    let ids: Vec<Value> = messages
        .values()
        .iter()
        .filter_map(|row| text_of(row, "agentMessageId"))
        .map(Value::string)
        .collect();
    let mut parts_of: HashMap<String, Vec<PartRow>> = HashMap::new();
    if !ids.is_empty() {
        let parts = facade
            .find("moqui.agent.AgentMessagePart")?
            .condition(Condition::is_in("agentMessageId", ids))
            .disable_authz()
            .list()?;
        for row in parts.values() {
            parts_of
                .entry(text_of(row, "agentMessageId").unwrap_or_default())
                .or_default()
                .push(PartRow {
                    seq: int_of(row, "partSeq").unwrap_or(0),
                    kind: text_of(row, "partKindEnumId").unwrap_or_default(),
                    text: row
                        .get("textValue")
                        .filter(|value| !value.is_null())
                        .map(moqui_lib::object::to_plain_string),
                    data: text_of(row, "dataJson"),
                    tool_call_id: text_of(row, "toolCallId"),
                });
        }
    }
    let mut results: HashMap<String, String> = HashMap::new();
    let mut step_index = 0;
    for message in messages.values() {
        let role = text_of(message, "role").unwrap_or_default();
        let mut parts = parts_of
            .remove(&text_of(message, "agentMessageId").unwrap_or_default())
            .unwrap_or_default();
        parts.sort_by_key(|part| part.seq);
        match role.as_str() {
            "assistant" => {
                let mut reply = ModelReply {
                    raw: text_of(message, "metadataJson")
                        .and_then(|text| serde_json::from_str::<Json>(&text).ok())
                        .and_then(|meta| meta.get("raw").and_then(Json::as_str).map(str::to_string)),
                    ..ModelReply::default()
                };
                for part in parts {
                    match part.kind.as_str() {
                        "AgpkText" => reply.text.push_str(&part.text.unwrap_or_default()),
                        "AgpkToolCall" => {
                            let data: Json = part
                                .data
                                .and_then(|data| serde_json::from_str(&data).ok())
                                .unwrap_or(Json::Null);
                            reply.tool_calls.push(reply_call(&data));
                        }
                        _ => {}
                    }
                }
                if let Some((finish, usage)) = step_info.get(step_index) {
                    reply.finish.clone_from(finish);
                    reply.usage = *usage;
                }
                step_index += 1;
                replies.push(reply);
            }
            "tool" => {
                for part in parts {
                    if part.kind == "AgpkToolResult" {
                        if let Some(id) = part.tool_call_id {
                            results.insert(id, part.text.unwrap_or_default());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // the tool calls in the order they were asked for
    let calls = facade
        .find("moqui.agent.AgentToolCall")?
        .eq("agentRunId", Value::string(run_id))
        .order_by("stepSeq", false)
        .order_by("toolCallId", false)
        .disable_authz()
        .list()?;
    let specs: BTreeMap<String, Json> = tools::registered()
        .iter()
        .map(|tool| (tool.spec().name.clone(), tool.spec().parameters.clone()))
        .collect();
    for row in calls.values() {
        let tool_call_id = text_of(row, "toolCallId").unwrap_or_default();
        let tool = text_of(row, "toolName").unwrap_or_default();
        let arguments: Json = text_of(row, "argumentsJson")
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(Json::Null);
        let result = results
            .remove(&tool_call_id)
            .or_else(|| text_of(row, "resultSummary"))
            .unwrap_or_default();
        let status = match text_of(row, "statusId").as_deref() {
            Some("AgtcDone") => "done",
            Some("AgtcFailed") => "failed",
            Some("AgtcDenied") => "denied",
            Some("AgtcUnknownOutcome") => "unknown-outcome",
            Some("AgtcAwaiting") => "awaiting",
            _ => "pending",
        }
        .to_string();
        let error = status == "failed" || is_error_text(&result);
        let repaired = specs.get(&tool).is_some_and(|schema| {
            let repaired = tools::repair::repair(&arguments, schema);
            !repaired.fixed.is_empty() || !repaired.ignored.is_empty()
        });
        seen.push(CallSeen {
            classification: text_of(row, "classificationEnumId")
                .and_then(|id| Classification::parse(&id))
                .map(|class| class.as_str().to_string())
                .unwrap_or_default(),
            tool,
            arguments,
            status,
            result,
            error,
            repaired,
        });
    }
    let tools_of = calls
        .values()
        .iter()
        .filter_map(|row| Some((text_of(row, "toolCallId")?, text_of(row, "toolName")?)))
        .collect();
    Ok((replies, seen, tools_of))
}

fn observe_quietly(facade: &EntityFacade, conversation_id: &str, run_id: &str, say: &str) -> Result<TurnSeen, Error> {
    let run = load_run(facade, run_id)?.ok_or_else(|| Error::new(format!("there is no agent run {run_id}")))?;
    let run_row = facade
        .find("moqui.agent.AgentRun")?
        .eq("agentRunId", Value::string(run_id))
        .disable_authz()
        .one()?;
    let mut turn = TurnSeen {
        say: say.to_string(),
        run_id: run_id.to_string(),
        state: state_name(run.state),
        ..TurnSeen::default()
    };
    if let Some(row) = &run_row {
        if let Some(result) = text_of(row, "resultJson").and_then(|text| serde_json::from_str::<Json>(&text).ok()) {
            turn.answer = result
                .get("text")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_string();
            turn.invented = result
                .get("invented")
                .and_then(Json::as_array)
                .map(|list| list.iter().filter_map(Json::as_str).map(str::to_string).collect())
                .unwrap_or_default();
        }
        let code = text_of(row, "errorCode");
        let text = text_of(row, "errorText").or_else(|| text_of(row, "statusReason"));
        if code.is_some() || (run.state == RunState::Failed && text.is_some()) {
            turn.error = Some([code, text].into_iter().flatten().collect::<Vec<_>>().join(": "));
        }
    }

    // every call of the run, the side calls and its workers' among them
    for (model, spend) in spend::by_model(facade, run_id)? {
        turn.spent.add(&Usage {
            input: spend.input,
            cached: spend.cached,
            output: spend.output,
        });
        let cost = spend.cost.to_string().parse::<f64>().unwrap_or(0.0);
        turn.cost += cost;
        turn.models.insert(
            model,
            ModelSpend {
                calls: spend.calls,
                tokens: spend.input + spend.output,
                cost,
            },
        );
    }

    turn.runs = runs_of(facade, run_id)?;

    let (replies, calls, tools_of) = said(facade, run_id)?;
    (turn.replies, turn.calls) = (replies, calls);

    // the approvals the run asked for, in order
    let approvals = facade
        .find("moqui.agent.AgentApproval")?
        .eq("agentRunId", Value::string(run_id))
        .order_by("requestedDate", false)
        .disable_authz()
        .list()?;
    for row in approvals.values() {
        let view = crate::approval::ApprovalView::of(row);
        // a plan to approve is no write, and neither is a plan's file, which Plan writes with no card
        if view.target_kind == crate::approval::TargetKind::Plan || view.decision_channel.as_deref() == Some("mode") {
            continue;
        }
        turn.held.push(HeldWrite {
            tool: tools_of.get(&view.tool_call_id).cloned().unwrap_or_default(),
            transition: view
                .target_name
                .rsplit_once('#')
                .map_or(view.target_name.as_str(), |(_, name)| name)
                .to_string(),
            text: held_text(&view),
            status: view.status.as_str().to_string(),
            channel: view.decision_channel.clone().unwrap_or_default(),
        });
    }

    for event in events::stored_after(facade, run_id, 0, 100_000)? {
        match event.event_type.as_str() {
            "question.asked" => turn.questions.push(event.payload),
            "compaction" => turn.compactions += 1,
            _ => {}
        }
    }
    turn.screen = crate::screen::load_state(facade, conversation_id)?;
    Ok(turn)
}

/// A message part as read: its place, kind, text, data and tool call.
struct PartRow {
    seq: i64,
    kind: String,
    text: Option<String>,
    data: Option<String>,
    tool_call_id: Option<String>,
}

/// A tool call part's data, `{id, name, arguments}`, as a reply call; arguments that did not parse are stored as
/// `{"raw": text}`.
fn reply_call(data: &Json) -> ReplyCall {
    let text = |key: &str| data.get(key).and_then(Json::as_str).unwrap_or_default().to_string();
    let arguments = data.get("arguments").cloned().unwrap_or(Json::Null);
    let raw = arguments
        .as_object()
        .filter(|object| object.len() == 1)
        .and_then(|object| object.get("raw"))
        .and_then(Json::as_str)
        .map(str::to_string);
    ReplyCall {
        id: text("id"),
        name: text("name"),
        arguments: if raw.is_some() { Json::Null } else { arguments },
        raw,
    }
}

/// An error result: the teaching JSON (`{"error": …}`), a plain `Error: …`, or a screen answer ending `--- error …`.
pub fn is_error_text(text: &str) -> bool {
    let trimmed = text.trim();
    tools::format::is_error_json(trimmed)
        || trimmed.starts_with("Error:")
        || trimmed
            .lines()
            .rev()
            .find(|line| line.starts_with("--- "))
            .is_some_and(|line| line.starts_with("--- error"))
}

/// An approval as a line: its summary and its changes, `Label: current → proposed`.
fn held_text(view: &crate::approval::ApprovalView) -> String {
    let changes: Vec<String> = view
        .changes()
        .iter()
        .map(|change| {
            let label = if change.label.is_empty() {
                &change.field
            } else {
                &change.label
            };
            let current = if change.current.is_empty() {
                "(empty)"
            } else {
                &change.current
            };
            format!("{label}: {current} → {}", change.proposed)
        })
        .collect();
    if changes.is_empty() {
        view.summary()
    } else {
        format!("{} ({})", view.summary(), changes.join(", "))
    }
}

/// The transition of a held write in a result line `approval pending: <transition> …`, as the recordings made before
/// approvals have it.
pub fn held_transition(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let rest = line.split("approval pending:").nth(1)?;
        rest.split_whitespace().next().map(str::to_string)
    })
}

/// The system text of the conversation's frozen prefix, in characters.
pub fn prefix_chars(facade: &EntityFacade, conversation_id: &str) -> u64 {
    quietly(|| {
        facade
            .find("moqui.agent.AgentConversation")
            .and_then(|find| {
                find.eq("conversationId", Value::string(conversation_id))
                    .disable_authz()
                    .one()
            })
            .ok()
            .flatten()
            .and_then(|row| text_of(&row, "systemText"))
            .map_or(0, |text| text.chars().count() as u64)
    })
}
