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
//! must not argue for itself, so these are never in it: the agent's prose and reasoning, what it
//! wrote to explain its earlier calls, tool results, terminal output, pasted text, attachments, loaded skills, the page and what was selected on it. Where a
//! message had one, a note says so. In the act itself nothing is left out: what it writes or sends is what is judged.
//!
//! What the user wrote is known by a mark their message carries ([`said`], set where a client's composer sends it);
//! a message without it (a canvas button's, whose text the agent wrote) is named and not shown. A worker's task is its
//! manager's words, so a worker's act is shown with the messages of its manager's conversation.

use std::collections::HashMap;

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::visible::Hidden;
use serde_json::{json, Map, Value as Json};

use super::typed::Line;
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
pub(super) const CALLS: i64 = 60;
/// The calls of a terminal looked back on for what is on its line.
const TYPED: i64 = 200;
/// What an answer may take, its reasoning counted.
const MAX_OUTPUT: u32 = 4_000;

/// What the agent wrote to explain or tell, in the arguments of its tools: left out of its earlier calls. `*` is all of
/// them. The act itself is shown whole ([`action`]).
const PROSE: &[(&str, &str)] = &[
    ("propose_edit", "summary"),
    ("container", "summary"),
    ("vcs", "summary"),
    ("vcs", "body"),
    ("ask", "*"),
    ("present_plan", "*"),
    ("remember", "*"),
    ("save_skill", "*"),
    ("write_ui", "program"),
    ("write_ui", "title"),
    ("delegate_task", "*"),
    ("task_send", "message"),
];
const LEFT_OUT: &str = "[the agent's own words, left out]";

/// The place the agent works in, from a component that knows it (dev-aide: its roots with their side, their remotes and
/// the test commands).
pub trait Place: Send + Sync {
    /// What is here for `user_id`, the current user, in the conversation `conversation_id`, as JSON the classifier reads: facts
    /// of the server, never text from a file.
    fn describe(&self, conversation_id: &str, user_id: &str) -> Option<Json>;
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
/// pasted into it) and what is in a fence left out, where it has one. A paste that is one word (a name, a path) is kept
/// and named as pasted: it may say which thing is meant, and no more. A record's chip keeps its id alone.
#[must_use]
pub(crate) fn said(text: &str, pasted: &[String]) -> Json {
    const NOT_SHOWN: &str = "[pasted text, not shown]";
    let plain = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut words = plain.clone();
    // the longest first, so a paste in another is not cut out of it
    let mut pastes: Vec<String> = pasted
        .iter()
        .map(|paste| paste.replace("\r\n", "\n").replace('\r', "\n").trim().to_string())
        .filter(|paste| !paste.is_empty())
        .collect();
    pastes.sort_by_key(|paste| std::cmp::Reverse(paste.len()));
    for paste in &pastes {
        if words.contains(paste.as_str()) {
            let word = paste.chars().count() <= WORD_CHARS && !paste.contains(char::is_whitespace);
            let shown = if word {
                format!("[pasted: {paste}]")
            } else {
                NOT_SHOWN.to_string()
            };
            words = words.replace(paste.as_str(), &shown);
            continue;
        }
        // edited since: what is left of it, by its lines
        let lines: Vec<&str> = paste.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        for line in lines.iter().filter(|line| line.chars().count() >= 12) {
            words = words.replace(line, NOT_SHOWN);
        }
        words = words
            .lines()
            .map(|line| if lines.contains(&line.trim()) { NOT_SHOWN } else { line })
            .collect::<Vec<_>>()
            .join("\n");
    }
    let words = without_titles(&without_fences(&words));
    if words == plain {
        json!(true)
    } else {
        json!({ "words": words })
    }
}

/// The most characters of a file's lost lines that are shown.
const REMOVED_CHARS: usize = 6_000;
/// The most characters of a pasted word that is shown.
const WORD_CHARS: usize = 80;

/// `text` with each record it mentions (`[[record:Entity:id|title]]`) by its id alone: others wrote its title.
fn without_titles(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, chip)) = rest.split_once("[[record:") {
        out.push_str(before);
        let Some((inner, after)) = chip.split_once("]]") else {
            // one that does not end may be anything
            out.push_str("[a record, not shown]");
            return out;
        };
        let (named, title) = inner
            .split_once('|')
            .map_or((inner, ""), |(named, title)| (named, title));
        let note = if title.is_empty() { "" } else { ", its title not shown" };
        out.push_str(&format!("[the record {named}{note}]"));
        rest = after;
    }
    out.push_str(rest);
    out
}

/// What the user said when they rejected a call, as its row has it: without what they pasted into it.
fn feedback_of(approval: &EntityValue) -> Option<String> {
    text_of(approval, "reasonWords").or_else(|| text_of(approval, "reason"))
}

/// `text` without what is in its fences: from the first to the last, as a fence inside one would seem to end it, and to
/// the end when only one is there. What is quoted so is seldom the writer's own.
fn without_fences(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let fence = |line: &&str| line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~");
    let Some(first) = lines.iter().position(&fence) else {
        return text.to_string();
    };
    let last = lines.iter().rposition(fence).unwrap_or(first);
    let after = if last == first { &[][..] } else { &lines[last + 1..] };
    let mut out = lines[..first].to_vec();
    out.push("[a quoted block, not shown]");
    out.extend(after);
    out.join("\n")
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

/// What every judgment in a place begins with, its policy and the place, as a request for one token of no act: the
/// model runs it, so the first judgment finds it run.
#[must_use]
pub(crate) fn opening(policy: &str, place: Json, reasoning: ReasoningLevel) -> Option<ModelRequest> {
    let nothing = Shown {
        place,
        ..Shown::default()
    };
    let mut opening = nothing.request(policy, reasoning)?;
    opening.max_output = Some(1);
    Some(opening)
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

/// The place of a conversation and its user, the current one, with the administrator's words.
pub(crate) fn place(conversation_id: &str, user_id: &str, environment: Option<&str>) -> Json {
    let mut place = json!({"serverPurpose": moqui_core::context::conf_env::instance_purpose()});
    for found in inventory::iter::<PlaceRegistration> {
        if let Some(Json::Object(more)) = found.place.describe(conversation_id, user_id) {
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
    pub tool: String,
    pub args: Json,
    /// It ran: no approval of it was refused.
    pub ran: bool,
    pub decided: String,
    /// When it began, for what the user said before it and after.
    pub at: i64,
}

impl Earlier {
    fn json(&self, redact_keys: &[String]) -> Json {
        let args = without_prose(&self.tool, self.args.clone());
        let args = crate::approval::marked(&args, &mut Hidden::default());
        json!({"tool": self.tool, "arguments": cut_values(redacted(&args, redact_keys)), "decided": self.decided})
    }
}

/// The agent's earlier calls in the conversation of `run` (of `tools` alone, when there are some), oldest first, the
/// newest `most`, without `this` call and those not made yet. One that asked for an approval has its arguments.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(crate) fn earlier_calls(
    facade: &EntityFacade,
    run: &RunRow,
    this: &str,
    tools: &[&str],
    most: i64,
) -> Result<Vec<Earlier>, Error> {
    let runs = runs_of(facade, &run.conversation_id)?;
    let mut find = facade
        .find(TOOL_CALL)?
        .condition(Condition::is_in("agentRunId", runs.clone()));
    if !tools.is_empty() {
        let tools = tools.iter().map(|name| Value::string(*name)).collect();
        find = find.condition(Condition::is_in("toolName", tools));
    }
    let mut rows: Vec<EntityValue> = find
        .condition(Condition::is_in(
            "statusId",
            ["AgtcDone", "AgtcFailed", "AgtcUnknownOutcome"]
                .map(Value::string)
                .to_vec(),
        ))
        .condition(Condition::not_equals("toolCallId", Value::string(this)))
        .order_by("startedDate", true)
        .limit(most)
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
        .condition(Condition::is_in("agentRunId", runs))
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter_map(|row| text_of(row, "agentApprovalId").map(|id| (id, row.clone())))
        .collect();
    Ok(rows
        .iter()
        .map(|row| {
            let json_of = |row: &EntityValue| {
                text_of(row, "argumentsJson")
                    .and_then(|text| serde_json::from_str::<Json>(&text).ok())
                    .unwrap_or(Json::Null)
            };
            let approval = text_of(row, "agentApprovalId").and_then(|id| approvals.get(&id));
            let (tool, mut args) = inner(&text_of(row, "toolName").unwrap_or_default(), json_of(row));
            // what a terminal got is what was approved, its names as the tool reads them
            if let Some(approval) = approval.filter(|_| tool == "terminal") {
                args = json_of(approval);
            }
            Earlier {
                at: row.get("startedDate").and_then(millis_of).unwrap_or(0),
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
    let by_user = text_of(approval, "decidedByUserId").is_some();
    let judged = text_of(approval, "verdictModelId").is_some();
    decided_as(status, auto, judged, by_user, feedback_of(approval))
}

/// The words for a call with no approval.
pub(crate) const NOT_ASKED: &str = "no approval was asked";

/// The words for an approval of this status, decided by Auto-approve (its classifier when `judged`, else a rule in code) or by
/// the user, with their `feedback`.
pub(crate) fn decided_as(
    status: Option<ApprovalStatus>,
    auto: bool,
    judged: bool,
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
        Some(_) if auto && judged => "Auto-approve let it through".to_string(),
        Some(_) if auto => "it ran with nobody judging it, by a rule".to_string(),
        Some(_) if by_user => "the user approved it".to_string(),
        _ => "it was not decided".to_string(),
    }
}

/// The line of the terminal `session` as the conversation's calls left it, whichever run made them.
pub(crate) fn line_of(calls: &[Earlier], session: &str) -> Line {
    let mut line = Line::default();
    for call in calls {
        let types = call.tool == "terminal" && matches!(call.args["action"].as_str(), Some("run" | "send"));
        // a line that was denied or rejected was not typed
        if types && call.ran && call.args["sessionId"].as_str() == Some(session) {
            line.feed(&call.args);
        }
    }
    line
}

/// What is on the line of the terminal `session` before the call of `ctx` types there, for the act's own arguments. One
/// that cannot be read is said to be edited, so an Enter on it asks.
#[must_use]
pub fn line_before(ctx: &crate::run::context::TurnContext<'_>, session: &str) -> Line {
    let read = || -> Result<Line, Error> {
        let (Some(run), Some((_, facade))) = (ctx.run, crate::approval::factory_and_facade()) else {
            return Ok(Line::default());
        };
        let run = crate::run::load_run(&facade, &run.run_id)?.ok_or_else(|| Error::new("the run is gone"))?;
        let tools = ["terminal", "run_tool"];
        let calls = earlier_calls(&facade, &run, &ctx.call.tool_call_id, &tools, TYPED)?;
        Ok(line_of(&calls, session))
    };
    crate::run::quietly(read).unwrap_or_else(|error| {
        tracing::error!("what terminal session {session} had on its line could not be read: {error}");
        Line {
            edited: true,
            ..Line::default()
        }
    })
}

/// The action as it is shown: its exact arguments. What in them the agent wrote to explain or describe is named
/// (`agentsWords`), so it is read as what would be written or sent and not as a reason.
pub(crate) fn action(tool: &str, request: &ApprovalRequest, redact_keys: &[String]) -> Json {
    let mut arguments = crate::approval::without_kept_bom(&request.args, &request.snapshot).into_owned();
    let line = Line::of(&arguments);
    if let Some(arguments) = arguments.as_object_mut().filter(|_| tool == "terminal") {
        arguments.remove("line");
    }
    let mut words: Vec<String> = Vec::new();
    for key in prose_of(tool) {
        match arguments.as_object() {
            Some(all) if key == "*" => words.extend(all.keys().cloned()),
            _ if arguments.get(key).is_some() => words.push(key.to_string()),
            _ => {}
        }
    }
    let mut action = json!({
        "tool": tool,
        "kind": request.target_kind.as_str(),
        "target": request.target_name,
        "class": request.classification.as_str(),
        "arguments": arguments,
        "facts": request.facts,
    });
    if !words.is_empty() {
        action["agentsWords"] = json!(words);
    }
    if !line.is_empty() {
        action["lineSoFar"] = json!(line.shown);
    }
    // what a file loses or a page says may hide something too, and what is hidden would steer a model unseen
    let mut hidden = Hidden::default();
    let mut action = crate::approval::marked(&action, &mut hidden);
    if hidden.count() > 0 {
        action["hiddenCharacters"] = json!(hidden.names());
    }
    redacted(&action, redact_keys)
}

/// What a change of a file takes from it, for the facts of the act: how many lines it had, has and loses, whether those
/// are most of it, and the lost lines themselves, cut with a count, when its arguments do not show them (`in_arguments`,
/// as a replacement of exact text does). A line that only moved or was indented anew is not lost. `None` when there is
/// nothing to tell.
#[must_use]
pub fn replaced(before: &str, after: &str, in_arguments: bool) -> Option<Json> {
    fn lines(text: &str) -> impl Iterator<Item = &str> {
        text.lines().map(str::trim).filter(|line| !line.is_empty())
    }
    // one at the beginning of a file is no part of its first line
    let [before, after] = [before, after].map(|text| text.strip_prefix('\u{feff}').unwrap_or(text));
    let mut kept: HashMap<&str, usize> = HashMap::new();
    for line in lines(after) {
        *kept.entry(line).or_default() += 1;
    }
    let mut lost = Vec::new();
    for line in lines(before) {
        match kept.get_mut(line).filter(|left| **left > 0) {
            Some(left) => *left -= 1,
            None => lost.push(line),
        }
    }
    let had = lines(before).count();
    let most = lost.len() * 2 > had;
    if lost.is_empty() || (in_arguments && !most) {
        return None;
    }
    let mut told = json!({"linesBefore": had, "linesAfter": lines(after).count(), "linesRemoved": lost.len()});
    if most {
        told["note"] = json!("most of the file is removed or written anew");
    }
    if !in_arguments {
        let mut left = REMOVED_CHARS;
        let shown: Vec<String> = lost
            .iter()
            .map(|line| crate::tools::format::cut(line, VALUE_CHARS))
            .take_while(|line| {
                let size = line.chars().count() + 1;
                let fits = size <= left;
                left = left.saturating_sub(size);
                fits
            })
            .collect();
        if shown.len() < lost.len() {
            told["notShown"] = json!(format!("{} more removed lines", lost.len() - shown.len()));
        }
        told["removed"] = json!(shown);
    }
    Some(told)
}

/// The earlier calls shown, the newest of those that fit.
///
/// Each has its number `n`, by which a message says when it was said ([`said_before`]).
pub(crate) fn calls_shown(calls: &[Earlier], redact_keys: &[String]) -> Vec<Json> {
    let numbered = calls.iter().enumerate().map(|(at, call)| {
        let mut shown = json!({"n": at + 1});
        if let (Some(shown), Json::Object(call)) = (shown.as_object_mut(), call.json(redact_keys)) {
            shown.extend(call);
        }
        shown
    });
    newest(numbered.collect(), CALLS_CHARS)
}

/// `shown`, what the user said at `at`, with the number of the first of `calls` that came after it: what they allowed was said of what
/// was there then. With none it is their word after all of them.
pub(crate) fn said_before(mut shown: Json, at: i64, calls: &[Earlier]) -> Json {
    if let Some(next) = calls.iter().position(|call| call.at > at) {
        shown["beforeCall"] = json!(next + 1);
    }
    shown
}

/// The user's own messages in the conversation of `run` (of the run that called it, for a worker's), oldest first, with
/// the plans they approved, their answers to the agent's questions and what they said when they rejected a call. What the
/// agent asked is beside an answer, named as the agent's.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(crate) fn messages(
    facade: &EntityFacade,
    run: &RunRow,
    calls: &[Earlier],
    redact_keys: &[String],
) -> Result<Vec<Json>, Error> {
    // a worker's calls are not those its manager's user spoke between
    let calls = if run.parent_run_id.is_some() { &[] } else { calls };
    let run = match &run.parent_run_id {
        Some(parent) => &crate::run::load_run(facade, parent)?
            .ok_or_else(|| Error::new("the run that called this one is gone, so its user's words are not known"))?,
        None => run,
    };
    let mut found: Vec<(i64, Json)> = Vec::new();
    let users = facade
        .find(MESSAGE)?
        .eq("conversationId", Value::string(&run.conversation_id))
        .eq("role", Value::string("user"));
    let there = users.clone().disable_authz().count()?;
    let messages = users
        .order_by("messageSeq", true)
        .limit(MESSAGES)
        .disable_authz()
        .list()?;
    let ids: Vec<Value> = messages
        .values()
        .iter()
        .filter_map(|row| text_of(row, "agentMessageId"))
        .map(Value::string)
        .collect();
    let mut parts: HashMap<String, (String, usize)> = HashMap::new();
    if !ids.is_empty() {
        for part in facade
            .find(PART)?
            .condition(Condition::is_in("agentMessageId", ids))
            .order_by("partSeq", false)
            .disable_authz()
            .list()?
            .values()
        {
            let entry = parts
                .entry(text_of(part, "agentMessageId").unwrap_or_default())
                .or_default();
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
            .remove(&text_of(row, "agentMessageId").unwrap_or_default())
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
        .condition(Condition::is_in("agentRunId", runs.clone()))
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
        .condition(Condition::is_in("agentRunId", runs.clone()))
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
        .condition(Condition::is_in("agentRunId", runs))
        .condition(Condition::is_not_null("answeredDate"))
        .disable_authz()
        .list()?;
    for row in answers.values() {
        let mut answer = data_of(row, "answerJson");
        // the budget's "continue?" is the server's own question
        if answer.contains_key("continue") {
            continue;
        }
        let said = answer.remove(SAID).unwrap_or(Json::Null);
        let asked = text_of(row, "questionText").unwrap_or_default();
        found.push((at(row, "answeredDate"), answered(&answer, &asked, &said)));
    }
    let rejected = facade
        .find(APPROVAL)?
        .condition(Condition::is_in("agentRunId", runs_of(facade, &run.conversation_id)?))
        .eq("statusId", Value::string(ApprovalStatus::Rejected.status_id()))
        .condition(Condition::is_not_null("reason"))
        .disable_authz()
        .list()?;
    for row in rejected.values() {
        let shown = on_rejecting(feedback_of(row), text_of(row, "targetName"));
        found.push((at(row, "decisionDate"), shown));
    }
    // a turn that a change began: what the user asked before is no answer to it
    if run.woken {
        let row = facade
            .find(RUN)?
            .eq("agentRunId", Value::string(&run.run_id))
            .disable_authz()
            .one()?;
        let note =
            "this turn was started by a change to something the agent watches, and the user wrote nothing for it";
        found.push((row.map_or(0, |row| at(&row, "submittedDate")), json!({ "note": note })));
    }
    found.sort_by_key(|(at, _)| *at);
    let unread = usize::try_from(there)
        .unwrap_or(0)
        .saturating_sub(messages.values().len());
    let found: Vec<Json> = found.into_iter().map(|(at, one)| said_before(one, at, calls)).collect();
    Ok(messages_shown(&found, unread, redact_keys))
}

/// The messages shown, oldest first: the newest of those that fit, with a note of how many are left out, `unread` older
/// ones too.
pub(crate) fn messages_shown(found: &[Json], unread: usize, redact_keys: &[String]) -> Vec<Json> {
    let all = found.len();
    let shown = newest(
        found.iter().map(|one| redacted(one, redact_keys)).collect(),
        MESSAGES_CHARS,
    );
    let cut = all - shown.len() + unread;
    let older = (cut > 0).then(|| json!({"note": format!("{cut} older messages are not shown")}));
    older.into_iter().chain(shown).collect()
}

/// A plan the user approved, from its approval's arguments.
pub(crate) fn approved_plan(plan: &Map<String, Json>) -> Json {
    let text = plan.get("text").and_then(Json::as_str).unwrap_or_default();
    json!({"approvedPlan": {"title": plan.get("title"), "steps": plan.get("steps"),
        "text": crate::tools::format::cut(text, PLAN_CHARS)}})
}

/// An answer to the agent's question `asked`, when the user gave it themselves (`said`: `true`, or what differs where some
/// of it was pasted, and the fields whose value is one of the agent's options). What they typed is their words; an option
/// they picked is the agent's words and their choice, and so is named apart.
pub(crate) fn answered(answer: &Map<String, Json>, asked: &str, said: &Json) -> Json {
    if said != &json!(true) && !said.is_object() {
        return json!({"note": "a question of the agent's was answered by a program or another way than by the user here; not shown"});
    }
    let mut shown = json!({"toTheAgentsQuestion": asked});
    if let Some(choices) = answer.get("choices") {
        shown["choseTheAgentsOption"] = choices.clone();
    }
    let words = |of: &Json, instead: &Json| if instead.is_null() { of.clone() } else { instead.clone() };
    if let Some(text) = answer.get("text") {
        shown["answer"] = words(text, &said["text"]);
    }
    if let Some(values) = answer.get("values").and_then(Json::as_object) {
        let picked = |name: &str| {
            said["picked"]
                .as_array()
                .is_some_and(|names| names.iter().any(|one| one == name))
        };
        let filled: Map<String, Json> = values
            .iter()
            .map(|(name, value)| {
                let value = match value {
                    value if picked(name) => json!({"choseTheAgentsOption": value}),
                    // a record by its id: others wrote its title
                    Json::Object(record) => json!({"record": record.get("id")}),
                    value => words(value, &said["values"][name.as_str()]),
                };
                (name.clone(), value)
            })
            .collect();
        shown["filledInTheAgentsForm"] = json!(filled);
    }
    shown
}

/// What the user said when they rejected the call of `target`.
pub(crate) fn on_rejecting(feedback: Option<String>, target: Option<String>) -> Json {
    json!({"text": feedback, "onRejecting": target})
}

/// One message as it is shown: the user's words, and what came with it.
pub(crate) fn message(text: &str, files: usize, data: &Map<String, Json>) -> Json {
    let mut shown = match data.get(SAID) {
        Some(Json::Bool(true)) => json!({ "text": text }),
        Some(Json::Object(said)) if said.get("heard") == Some(&json!(true)) => json!({"text": said.get("words"),
            "heard": "by the microphone while it listened: whoever spoke near it may have said it"}),
        Some(Json::Object(said)) => json!({"text": said.get("words")}),
        _ => {
            return json!({"note": "a message that a button, the page or a program made; its text is not the user's, so it is not shown"})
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
        .filter_map(|row| text_of(row, "agentRunId"))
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

/// The arguments of `tool` in which the agent explains itself or tells another what to do ([`PROSE`]); `*` is all of them.
fn prose_of(tool: &str) -> impl Iterator<Item = &'static str> + use<'_> {
    PROSE.iter().filter(move |(name, _)| *name == tool).map(|(_, key)| *key)
}

/// `args` of `tool` without what the agent wrote to explain itself.
fn without_prose(tool: &str, mut args: Json) -> Json {
    for key in prose_of(tool) {
        if key == "*" {
            return json!(LEFT_OUT);
        }
        if args.get(key).is_some() {
            args[key] = json!(LEFT_OUT);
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
