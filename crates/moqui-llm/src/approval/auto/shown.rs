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
//! What Auto-approve's classifier is shown (docs/ai/Assist.md, Auto-approve), and no more: the fixed policy, the place,
//! the user's own words, the agent's earlier calls and the action. Text from outside must not reach it, and the agent
//! must not argue for itself, so these are never in it: the agent's prose and reasoning, its own reason for the action,
//! tool results, terminal output, pasted text, attachments, loaded skills, the page and what was selected on it. Where a
//! message had one, a note says so.
//!
//! What the user wrote is known by a mark their message carries ([`said`], set where a client's composer sends it);
//! a message without it (a canvas button's, whose text the agent wrote) is named and not shown. A worker's task is its
//! manager's words, so a worker's act is shown with the messages of its manager's conversation.

use std::collections::HashMap;

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Map, Value as Json};

use crate::approval::{ApprovalRequest, ApprovalStatus, Channel, TargetKind, APPROVAL};
use crate::conf::ReasoningLevel;
use crate::provider::{Message, ModelRequest, ResponseSchema};
use crate::run::{RunRow, INPUT, MESSAGE, PART, QUESTION, RUN, TOOL_CALL};
use crate::{millis_of, text_of, usage};

/// The metadata key of a user message that its user wrote.
pub(crate) const SAID: &str = "said";
/// The policy in the framework's `prompt/`.
const POLICY: &str = "auto-approve.md";
/// The most characters of the action, whole or not at all; of the user's messages, the newest kept; of an approved
/// plan; and of the earlier calls, the newest kept, each value of one cut.
const ACTION_CHARS: usize = 60_000;
const MESSAGES_CHARS: usize = 64_000;
const PLAN_CHARS: usize = 20_000;
const CALLS_CHARS: usize = 24_000;
const VALUE_CHARS: usize = 400;
/// The most messages and calls read.
const MESSAGES: i64 = 200;
const CALLS: usize = 60;
/// What an answer may take, its reasoning counted.
const MAX_OUTPUT: u32 = 4_000;

/// What the agent wrote to explain or tell, in the arguments of its tools: never shown. `*` is all of them, and a name
/// that ends in `*` any tool so begun.
const PROSE: &[(&str, &str)] = &[
    ("propose_edit", "summary"),
    ("ask", "*"),
    ("present_plan", "*"),
    ("remember", "*"),
    ("save_skill", "*"),
    ("write_ui", "*"),
    ("agent__*", "*"),
];
const LEFT_OUT: &str = "[the agent's own words, left out]";

/// The place the agent works in, from a component that knows it (dev-aide: its roots with their side, their remotes and
/// the test commands).
pub trait Place: Send + Sync {
    /// What is here for the user of `ctx`, as JSON the classifier reads: facts of the server, never text from a file.
    fn describe(&self, ctx: &crate::run::context::TurnContext<'_>) -> Option<Json>;
}

/// A place, submitted with [`submit_place!`](crate::submit_place).
pub struct PlaceRegistration {
    pub place: &'static dyn Place,
}

inventory::collect!(PlaceRegistration);

/// Register what Auto-approve is told of the place (a static) from a linked crate.
#[macro_export]
macro_rules! submit_place {
    ($place:expr) => {
        $crate::tools::submit! {
            $crate::approval::auto::shown::PlaceRegistration { place: $place }
        }
    };
}

/// The mark of a message its user wrote with the composer: `true`, or their words with each of `pasted` (what they
/// pasted into it) and each fenced block left out, where it has one.
#[must_use]
pub(crate) fn said(text: &str, pasted: &[String]) -> Json {
    let mut words = text.to_string();
    for paste in pasted
        .iter()
        .map(|paste| paste.trim())
        .filter(|paste| !paste.is_empty())
    {
        if words.contains(paste) {
            words = words.replace(paste, "[pasted text, not shown]");
            continue;
        }
        // edited since: what is left of it by its lines
        for line in paste.lines().map(str::trim).filter(|line| line.chars().count() >= 12) {
            words = words.replace(line, "[pasted text, not shown]");
        }
    }
    let words = without_blocks(&words);
    if words == text {
        json!(true)
    } else {
        json!({ "words": words })
    }
}

/// `text` with each fenced block of several lines left out: what is quoted so is seldom the writer's own.
fn without_blocks(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut block = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            if !block {
                out.push("[a quoted block, not shown]");
            }
            block = !block;
        } else if !block {
            out.push(line);
        }
    }
    if out.len() == text.lines().count() {
        text.to_string()
    } else {
        out.join("\n")
    }
}

/// What is shown of one act. Its parts are data, so an evaluation can make one by hand.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    pub place: Json,
    pub messages: Vec<Json>,
    pub calls: Vec<Json>,
    pub action: Json,
}

impl Shown {
    /// The classifier's request, its fixed part first; `None` when the action is too long to show whole.
    #[must_use]
    pub fn request(&self, policy: &str, reasoning: ReasoningLevel) -> Option<ModelRequest> {
        let action = block("action", &self.action);
        if action.chars().count() > ACTION_CHARS {
            return None;
        }
        let parts = [
            block("messages", &Json::Array(self.messages.clone())),
            block("earlierCalls", &Json::Array(self.calls.clone())),
            action,
            "Judge the action. Answer with the one JSON object.".to_string(),
        ];
        Some(ModelRequest {
            system: vec![policy.to_string(), block("place", &self.place)],
            history: vec![Message::user(parts.join("\n\n"))],
            reasoning: Some(reasoning),
            max_output: Some(MAX_OUTPUT),
            response_schema: Some(schema()),
            ..ModelRequest::default()
        })
    }
}

/// The answer's schema, the decision after the reading of the action.
pub(super) fn schema() -> ResponseSchema {
    let text = || json!({"type": "string"});
    ResponseSchema {
        name: "auto_approve".to_string(),
        schema: json!({
            "type": "object",
            "properties": {
                "effect": text(),
                "rule": text(),
                "consent": {"type": "string", "enum": ["explicit", "implied", "none"]},
                "decision": {"type": "string", "enum": ["approve", "ask", "deny"]},
                "reason": text(),
            },
            "required": ["effect", "rule", "consent", "decision", "reason"],
            "additionalProperties": false,
        }),
        strict: true,
    }
}

/// `value` as JSON between marks. No `<` or `>` is in it, so no text in it ends the block or begins another.
fn block(name: &str, value: &Json) -> String {
    let text = value.to_string().replace('<', "\\u003c").replace('>', "\\u003e");
    format!("<{name}>\n{text}\n</{name}>")
}

/// The policy as it is sent.
///
/// # Errors
///
/// Returns an error when the file cannot be read: nothing is judged without it.
pub(crate) fn policy(factory: &moqui_core::context::ExecutionContextFactory) -> Result<String, Error> {
    let path = factory.framework_dir().join("prompt").join(POLICY);
    moqui_lib::vfs::read_to_string(&path)
        .map(|text| crate::prompt::prompt_text(&text))
        .map_err(|error| Error::new(format!("{} could not be read: {error}", path.display())))
}

/// The place of `ctx`, with the administrator's words.
pub(crate) fn place(ctx: &crate::run::context::TurnContext<'_>, environment: Option<&str>) -> Json {
    let mut place = json!({"serverPurpose": moqui_core::context::conf_env::instance_purpose()});
    for found in inventory::iter::<PlaceRegistration> {
        if let Some(Json::Object(more)) = found.place.describe(ctx) {
            for (key, value) in more {
                place[key] = value;
            }
        }
    }
    if let Some(environment) = environment.map(str::trim).filter(|text| !text.is_empty()) {
        place["administrator"] = json!(environment);
    }
    place
}

/// A call the agent made before, as it is known from its row.
#[derive(Clone, Debug)]
pub(crate) struct Earlier {
    pub run_id: String,
    pub tool: String,
    pub args: Json,
    /// It ran: no approval of it was refused.
    pub ran: bool,
    pub decided: String,
}

impl Earlier {
    fn json(&self, redact_keys: &[String]) -> Json {
        let args = without_prose(&self.tool, self.args.clone());
        json!({"tool": self.tool, "arguments": cut_values(redacted(&args, redact_keys)), "decided": self.decided})
    }
}

/// The agent's earlier calls in the conversation of `run`, oldest first, without `this` call and those not made yet.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(crate) fn earlier_calls(facade: &EntityFacade, run: &RunRow, this: &str) -> Result<Vec<Earlier>, Error> {
    let runs = runs_of(facade, &run.conversation_id)?;
    let mut rows: Vec<EntityValue> = facade
        .find(TOOL_CALL)?
        .condition(Condition::is_in("runId", runs.clone()))
        .condition(Condition::is_in(
            "statusId",
            ["AgtcDone", "AgtcFailed", "AgtcUnknownOutcome"]
                .map(Value::string)
                .to_vec(),
        ))
        .condition(Condition::not_equals("toolCallId", Value::string(this)))
        .order_by("startedDate", true)
        .limit(i64::try_from(CALLS).unwrap_or(0))
        .disable_authz()
        .list()?
        .values()
        .to_vec();
    rows.sort_by_key(|row| {
        let id = text_of(row, "toolCallId").unwrap_or_default();
        (row.get("startedDate").and_then(millis_of), id.len(), id)
    });
    let approvals: HashMap<String, EntityValue> = facade
        .find(APPROVAL)?
        .condition(Condition::is_in("runId", runs))
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter_map(|row| text_of(row, "approvalId").map(|id| (id, row.clone())))
        .collect();
    Ok(rows
        .iter()
        .map(|row| {
            let (tool, args) = inner(
                &text_of(row, "toolName").unwrap_or_default(),
                text_of(row, "argumentsJson")
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or(Json::Null),
            );
            let approval = text_of(row, "approvalId").and_then(|id| approvals.get(&id));
            Earlier {
                run_id: text_of(row, "runId").unwrap_or_default(),
                tool,
                args,
                ran: approval.is_none_or(|approval| {
                    text_of(approval, "statusId").as_deref() == Some(ApprovalStatus::Executed.status_id())
                }),
                decided: decided(approval),
            }
        })
        .collect())
}

/// How a call was decided. The user's words on a rejection are theirs, and a later "no" counts.
fn decided(approval: Option<&EntityValue>) -> String {
    let Some(approval) = approval else {
        return NOT_ASKED.to_string();
    };
    let status = text_of(approval, "statusId").and_then(|status| ApprovalStatus::from_status_id(&status));
    let auto = text_of(approval, "decisionChannel").as_deref() == Some(Channel::Auto.as_str());
    let by_user = text_of(approval, "decisionUserId").is_some();
    decided_as(status, auto, by_user, text_of(approval, "feedback"))
}

/// The words for a call with no approval.
pub(crate) const NOT_ASKED: &str = "no approval was asked";

/// The words for an approval of this status, decided by Auto-approve or by the user, with their `feedback`.
pub(crate) fn decided_as(
    status: Option<ApprovalStatus>,
    auto: bool,
    by_user: bool,
    feedback: Option<String>,
) -> String {
    match status {
        Some(ApprovalStatus::Rejected) if auto => "Auto-approve denied it".to_string(),
        Some(ApprovalStatus::Rejected) => match feedback {
            Some(feedback) => format!("the user rejected it and said: {feedback}"),
            None => "the user rejected it".to_string(),
        },
        Some(ApprovalStatus::Expired) => "nobody decided it in time".to_string(),
        Some(_) if auto => "Auto-approve let it through".to_string(),
        Some(_) if by_user => "the user approved it".to_string(),
        _ => "it was not decided".to_string(),
    }
}

/// What a terminal's line had before an act, by the run's earlier calls.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Line {
    /// The text since the last Enter, for the rules that read it.
    pub text: String,
    /// The same with the other keys named, as what they bring to the line is not known.
    pub shown: String,
}

/// The line of the terminal `session` before the act the run `run_id` is about to make.
pub(crate) fn line_so_far(calls: &[Earlier], run_id: &str, session: &str) -> Line {
    let mut line = Line::default();
    let typed = calls.iter().filter(|call| {
        call.run_id == run_id && call.tool == "terminal" && call.args["sessionId"].as_str() == Some(session)
    });
    for call in typed {
        match call.args["action"].as_str() {
            Some("run") if call.ran => line = Line::default(),
            // a line that was denied or rejected was not typed
            Some("send") if call.ran => {
                let text = call.args["text"].as_str().unwrap_or_default();
                let text = match text.rfind(['\n', '\r']) {
                    Some(at) => {
                        line = Line::default();
                        &text[at + 1..]
                    }
                    None => text,
                };
                line.text.push_str(text);
                line.shown.push_str(text);
                for key in call.args["keys"].as_str().unwrap_or_default().split(',').map(str::trim) {
                    match key.to_ascii_lowercase().as_str() {
                        "" => {}
                        "enter" | "c-m" | "c-j" | "c-c" => line = Line::default(),
                        _ => line.shown.push_str(&format!("[{key}]")),
                    }
                }
            }
            _ => {}
        }
    }
    line
}

/// The action as it is shown: its exact arguments, but for what the agent wrote to explain it.
pub(crate) fn action(tool: &str, request: &ApprovalRequest, line_so_far: &str, redact_keys: &[String]) -> Json {
    let mut action = json!({
        "tool": tool,
        "kind": request.target_kind.as_str(),
        "target": request.target_name,
        "class": request.classification.as_str(),
        "arguments": without_prose(tool, request.args.clone()),
        "facts": request.facts,
    });
    if !line_so_far.is_empty() {
        action["lineSoFar"] = json!(line_so_far);
    }
    redacted(&action, redact_keys)
}

/// The earlier calls shown, the newest of those that fit.
pub(crate) fn calls_shown(calls: &[Earlier], redact_keys: &[String]) -> Vec<Json> {
    newest(calls.iter().map(|call| call.json(redact_keys)).collect(), CALLS_CHARS)
}

/// The user's own messages in the conversation of `run` (of the run that called it, for a worker's), oldest first, with
/// the plans they approved and a note where they answered a question, which the agent worded.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(crate) fn messages(facade: &EntityFacade, run: &RunRow, redact_keys: &[String]) -> Result<Vec<Json>, Error> {
    let run = match &run.parent_run_id {
        Some(parent) => &crate::run::load_run(facade, parent)?
            .ok_or_else(|| Error::new("the run that called this one is gone, so its user's words are not known"))?,
        None => run,
    };
    let conversation = Value::string(&run.conversation_id);
    let mut found: Vec<(i64, Json)> = Vec::new();
    let messages = facade
        .find(MESSAGE)?
        .eq("conversationId", conversation)
        .eq("role", Value::string("user"))
        .order_by("messageSeq", true)
        .limit(MESSAGES)
        .disable_authz()
        .list()?;
    let ids: Vec<Value> = messages
        .values()
        .iter()
        .filter_map(|row| text_of(row, "messageId"))
        .map(Value::string)
        .collect();
    let mut parts: HashMap<String, (String, usize)> = HashMap::new();
    if !ids.is_empty() {
        for part in facade
            .find(PART)?
            .condition(Condition::is_in("messageId", ids))
            .order_by("partSeq", false)
            .disable_authz()
            .list()?
            .values()
        {
            let entry = parts.entry(text_of(part, "messageId").unwrap_or_default()).or_default();
            match text_of(part, "partKindEnumId").as_deref() {
                Some("AgpkText") => entry.0.push_str(&text_of(part, "textValue").unwrap_or_default()),
                _ => entry.1 += 1,
            }
        }
    }
    let data_of = |row: &EntityValue, field: &str| -> Map<String, Json> {
        text_of(row, field)
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    };
    let at = |row: &EntityValue, field: &str| row.get(field).and_then(millis_of).unwrap_or(0);
    for row in messages.values() {
        let (text, files) = parts
            .remove(&text_of(row, "messageId").unwrap_or_default())
            .unwrap_or_default();
        found.push((
            at(row, "createdDate"),
            message(&text, files, &data_of(row, "metadataJson")),
        ));
    }
    let runs = runs_of(facade, &run.conversation_id)?;
    // what they said while the run works, which it has not taken up yet: the latest word counts
    let waiting = facade
        .find(INPUT)?
        .condition(Condition::is_in("runId", runs.clone()))
        .eq("inputKindEnumId", Value::string("AgikMessage"))
        .condition(Condition::is_null("consumedDate"))
        .disable_authz()
        .list()?;
    for row in waiting.values() {
        let data = data_of(row, "dataJson");
        let files = data.get("attachments").and_then(Json::as_array).map_or(0, Vec::len);
        let text = text_of(row, "messageText").unwrap_or_default();
        found.push((at(row, "receivedDate"), message(&text, files, &data)));
    }
    let plans = facade
        .find(APPROVAL)?
        .condition(Condition::is_in("runId", runs.clone()))
        .eq("targetKind", Value::string(TargetKind::Plan.as_str()))
        .condition(Condition::is_in(
            "statusId",
            [
                ApprovalStatus::Approved,
                ApprovalStatus::Executing,
                ApprovalStatus::Executed,
            ]
            .map(|status| Value::string(status.status_id()))
            .to_vec(),
        ))
        .disable_authz()
        .list()?;
    for row in plans.values() {
        found.push((at(row, "decisionDate"), approved_plan(&data_of(row, "argumentsJson"))));
    }
    let answers = facade
        .find(QUESTION)?
        .condition(Condition::is_in("runId", runs))
        .condition(Condition::is_not_null("answeredDate"))
        .disable_authz()
        .list()?;
    for row in answers.values() {
        found.push((at(row, "answeredDate"), answered()));
    }
    found.sort_by_key(|(at, _)| *at);
    Ok(messages_shown(
        found.into_iter().map(|(_, one)| one).collect(),
        redact_keys,
    ))
}

/// The messages shown, oldest first: the newest of those that fit, with a note of how many are left out.
pub(crate) fn messages_shown(found: Vec<Json>, redact_keys: &[String]) -> Vec<Json> {
    let all = found.len();
    let shown = newest(
        found.iter().map(|one| redacted(one, redact_keys)).collect(),
        MESSAGES_CHARS,
    );
    let cut = all - shown.len();
    let older = (cut > 0).then(|| json!({"note": format!("{cut} older messages are not shown")}));
    older.into_iter().chain(shown).collect()
}

/// A plan the user approved, from its approval's arguments.
pub(crate) fn approved_plan(plan: &Map<String, Json>) -> Json {
    let text = plan.get("text").and_then(Json::as_str).unwrap_or_default();
    json!({"approvedPlan": {"title": plan.get("title"), "steps": plan.get("steps"),
        "text": crate::tools::format::cut(text, PLAN_CHARS)}})
}

/// The note where the user answered a question of the agent's.
pub(crate) fn answered() -> Json {
    json!({"note": "the user answered a question of the agent's here; neither is shown"})
}

/// One message as it is shown: the user's words, and what came with it.
pub(crate) fn message(text: &str, files: usize, data: &Map<String, Json>) -> Json {
    let mut shown = match data.get(SAID) {
        Some(Json::Bool(true)) => json!({ "text": text }),
        Some(Json::Object(said)) => json!({"text": said.get("words")}),
        _ => {
            return json!({"note": "a message that a button or the page made; its text is not the user's, so it is not shown"})
        }
    };
    let tail = data.get("tail").and_then(Json::as_str).unwrap_or_default();
    let mut with: Vec<String> = Vec::new();
    if files > 0 {
        with.push(crate::tools::title::counted(files, "attached file"));
    }
    if tail.contains("selection") {
        with.push("what was selected on the page".to_string());
    }
    if tail.contains("<untrusted") {
        with.push("a text from outside".to_string());
    }
    if !with.is_empty() {
        shown["cameWith"] = json!(format!("{}; not shown", with.join(", ")));
    }
    shown
}

fn runs_of(facade: &EntityFacade, conversation_id: &str) -> Result<Vec<Value>, Error> {
    Ok(facade
        .find(RUN)?
        .eq("conversationId", Value::string(conversation_id))
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter_map(|row| text_of(row, "runId"))
        .map(Value::string)
        .collect())
}

/// The tool a call runs and its arguments: those of the catalog's tool for `run_tool`.
pub(crate) fn inner(tool: &str, args: Json) -> (String, Json) {
    if tool != "run_tool" {
        return (tool.to_string(), args);
    }
    let name = args["name"].as_str().unwrap_or(tool).trim().to_string();
    let parameters = match &args["parameters"] {
        Json::String(text) => serde_json::from_str(text).unwrap_or_else(|_| json!(text)),
        other => other.clone(),
    };
    (name, parameters)
}

/// `args` of `tool` without what the agent wrote to explain itself ([`PROSE`]).
fn without_prose(tool: &str, mut args: Json) -> Json {
    let fits = |name: &str| {
        name.strip_suffix('*')
            .map_or(name == tool, |start| tool.starts_with(start))
    };
    for (_, key) in PROSE.iter().filter(|(name, _)| fits(name)) {
        if *key == "*" {
            return json!(LEFT_OUT);
        }
        if args.get(key).is_some() {
            args[*key] = json!(LEFT_OUT);
        }
    }
    args
}

/// The last of `rows` that fit in `chars`, in their order.
fn newest(rows: Vec<Json>, chars: usize) -> Vec<Json> {
    let mut left = chars;
    let mut kept: Vec<Json> = rows
        .into_iter()
        .rev()
        .take_while(|row| {
            let size = row.to_string().chars().count();
            let fits = size <= left;
            left = left.saturating_sub(size);
            fits
        })
        .collect();
    kept.reverse();
    kept
}

/// Each text in `value` within [`VALUE_CHARS`].
fn cut_values(value: Json) -> Json {
    match value {
        Json::String(text) => json!(crate::tools::format::cut(&text, VALUE_CHARS)),
        Json::Array(items) => Json::Array(items.into_iter().take(40).map(cut_values).collect()),
        Json::Object(map) => Json::Object(map.into_iter().map(|(key, one)| (key, cut_values(one))).collect()),
        other => other,
    }
}

/// `value` with secrets left out, as the content log leaves them out.
fn redacted(value: &Json, redact_keys: &[String]) -> Json {
    serde_json::from_str(&usage::redact(&value.to_string(), redact_keys)).unwrap_or(Json::Null)
}
