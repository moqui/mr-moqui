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

//! The admin services of System › LLM › Conversations, Runs and Approvals (plan 4.18, D12): the content of a
//! conversation, a run or an approval (messages, tool arguments and results, event payloads, approval arguments and
//! snapshots) is shown to its own user, or to a user with `AgentAudit`, whose every read is logged in
//! `AgentAuditLog`; `AgentAdmin` alone shows only what the lists show (who, when, which agent, the status and the
//! counts). An admin may cancel any run, which stops it and drives nothing; nobody acts in another user's
//! conversation.

use std::collections::BTreeMap;

use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value, ValueMap};
use serde_json::Value as Json;

use crate::run::{self, quietly};
use crate::text_of;
use crate::tools::data::credential_name;
use moqui_core::context::ExecutionContext;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, get_audit_view)?;
    rust_service!(map, cancel_run_admin)?;
    Ok(())
}

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, Error>;

/// A transcript line or a payload is cut here.
const TEXT_CHARS: usize = 8000;
/// Rows of each list read at most.
const MAX_ROWS: i64 = 2000;

fn text(parameters: &Parameters, key: &str) -> Option<String> {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn add_error(text: impl Into<String>) {
    let text = text.into();
    ExecutionContext::with_current(|ctx| ctx.message().add_error(text));
}

fn cut(text: &str) -> String {
    if text.chars().count() <= TEXT_CHARS {
        return text.to_string();
    }
    let mut out: String = text.chars().take(TEXT_CHARS).collect();
    out.push('…');
    out
}

/// The name a field of a row has in the answer: the keys named for their entity (K3) answer by the names the screens
/// and callers have always read.
fn answer_name(name: &str) -> &str {
    match name {
        "agentRunId" => "runId",
        "agentApprovalId" => "approvalId",
        "agentMessageId" => "messageId",
        "agentArtifactId" => "artifactId",
        "agentHandoffId" => "handoffId",
        other => other,
    }
}

/// A row as a map, its JSON text fields pretty-printed and its long texts cut; its keys by [`answer_name`].
fn row_map(row: &EntityValue) -> Value {
    Value::Map(fields_map(row, |_, text| text.into()))
}

/// [`row_map`]'s map, each text as `shown` gives it for its field's name.
fn fields_map<'a>(
    row: &'a EntityValue,
    shown: impl Fn(&str, &'a str) -> std::borrow::Cow<'a, str>,
) -> ValueMap {
    let mut out = ValueMap::default();
    for (name, value) in row.fields() {
        let value = match value {
            Value::String(text) => {
                let text = shown(name, text);
                let pretty = (name.ends_with("Json"))
                    .then(|| serde_json::from_str::<Json>(&text).ok())
                    .flatten()
                    .and_then(|json| serde_json::to_string_pretty(&json).ok());
                Value::string(cut(pretty.as_deref().unwrap_or(&text)))
            }
            other => other.clone(),
        };
        out.insert(answer_name(name).to_string(), value);
    }
    out
}

fn list(facade: &EntityFacade, entity: &str, field: &str, id: &str, order: &[&str]) -> Result<Vec<EntityValue>, Error> {
    let mut find = facade
        .find(entity)?
        .eq(field, Value::string(id))
        .limit(MAX_ROWS)
        .disable_authz();
    for name in order {
        find = find.order_by(name, false);
    }
    Ok(find.list()?.values().to_vec())
}

/// What a viewer may see of another's content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MayRead {
    No,
    /// It is their own.
    Own,
    /// With `AgentAudit`: the read was logged.
    Audited,
    /// With `AgentAudit`, but the conversation is private and the viewer gave no reason: nothing is shown or logged yet.
    NeedsReason,
}

impl MayRead {
    pub(crate) fn shown(self) -> bool {
        matches!(self, MayRead::Own | MayRead::Audited)
    }

    pub(crate) fn audited(self) -> bool {
        self == MayRead::Audited
    }
}

/// Why a viewer reads another's content.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Reason<'a> {
    /// What the viewer said.
    pub stated: Option<&'a str>,
    /// What the log has when they said nothing.
    pub otherwise: &'a str,
}

impl<'a> Reason<'a> {
    pub(crate) fn of(otherwise: &'a str) -> Self {
        Self {
            stated: None,
            otherwise,
        }
    }
}

/// What a private conversation asks of one who opens another's.
const SAY_WHY: &str =
    "This conversation is private. Say why you open it: the reason is kept in the audit log, and its \
user is told who read it and why.";

/// Whether an agent does the work here: one of a run, one of another program, or a render for either. It reads nothing by the
/// `AgentAudit` of its user, whose reading is a person's and is logged as theirs.
pub(crate) fn for_an_agent() -> bool {
    moqui_core::user::withhold::agent_at_work().is_some() || moqui_core::screen::agent_render()
}

/// Whether `AgentAudit` is the viewer's to use here. All that asks for the permission asks this, as the scripts ask `mayAudit` of
/// `org/moqui/agent/AgentAudit.js`, which is the same.
pub(crate) fn may_audit() -> bool {
    !for_an_agent() && moqui_core::user::has_permission("AgentAudit").unwrap_or(false)
}

/// Whether the viewer may read the content of `target`'s rows: their own, or with `AgentAudit`, which is logged, but not
/// to an agent of theirs ([`for_an_agent`]). A private conversation is read only for a stated reason, and its user is told ([`crate::private`]).
pub(crate) fn may_read(
    facade: &EntityFacade,
    target: Option<&str>,
    conversation_id: Option<&str>,
    run_id: Option<&str>,
    reason: Reason<'_>,
) -> Result<MayRead, Error> {
    let viewer = moqui_core::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty());
    let Some(viewer) = viewer else {
        return Ok(MayRead::No);
    };
    // not to an agent on a model elsewhere, where the conversation keeps to local ones
    if conversation_id.is_some_and(|id| run::wall::closed(facade, id)) {
        return Ok(MayRead::No);
    }
    if target == Some(viewer.as_str()) {
        return Ok(MayRead::Own);
    }
    if !may_audit() {
        return Ok(MayRead::No);
    }
    let stated = reason.stated.map(str::trim).filter(|reason| !reason.is_empty());
    let private = conversation_id.is_some_and(|id| crate::private::is_private(facade, id));
    if private && stated.is_none() {
        return Ok(MayRead::NeedsReason);
    }
    let reason = stated.unwrap_or(reason.otherwise);
    let mut log = facade.make_value("moqui.agent.AgentAuditLog")?;
    log.set_sequenced_id_primary(facade)?;
    log.set("auditorUserId", Value::string(&viewer));
    if let Some(target) = target {
        log.set("targetUserId", Value::string(target));
    }
    if let Some(conversation_id) = conversation_id {
        log.set("conversationId", Value::string(conversation_id));
    }
    if let Some(run_id) = run_id {
        log.set("agentRunId", Value::string(run_id));
    }
    log.set("reason", Value::string(reason));
    log.set("auditDate", moqui_core::user::now_value());
    log.create(facade)?;
    if let (true, Some(target)) = (private, target) {
        tell_read(target, conversation_id.unwrap_or_default(), reason);
    }
    Ok(MayRead::Audited)
}

/// Its user is told in their inbox that a private conversation was read, by whom and why.
fn tell_read(user_id: &str, conversation_id: &str, reason: &str) {
    let auditor = moqui_core::user::current_username()
        .ok()
        .flatten()
        .unwrap_or_else(|| "an administrator".to_string());
    let title = format!(
        "{auditor} read your private conversation: {}",
        crate::tools::format::cut(reason, 200)
    );
    ExecutionContext::with_current(|ec| {
        crate::trigger::inbox(
            ec.factory(),
            &[user_id.to_string()],
            &title,
            &serde_json::json!({"kind": "privateRead", "conversationId": conversation_id, "auditor": auditor,
                "reason": reason}),
        );
    });
}

/// One transcript line of a message: its text parts, its tool calls as `→ name(arguments)` and its tool results as
/// `← name: text`, redacted.
fn message_line(facade: &EntityFacade, message: &EntityValue, extra: &[String]) -> Result<Value, Error> {
    let message_id = text_of(message, "agentMessageId").unwrap_or_default();
    let parts = list(facade, run::PART, "agentMessageId", &message_id, &["partSeq"])?;
    let mut lines = Vec::new();
    for part in &parts {
        let data = text_of(part, "dataJson").and_then(|text| serde_json::from_str::<Json>(&text).ok());
        match text_of(part, "partKindEnumId").as_deref() {
            Some("AgpkToolCall") => {
                let data = data.unwrap_or(Json::Null);
                let arguments = data.get("arguments").map(Json::to_string).unwrap_or_default();
                let name = data.get("name").and_then(Json::as_str).unwrap_or_default();
                lines.push(format!("→ {name}({})", call_as_audited(&arguments, name, extra)));
            }
            Some("AgpkToolResult") => {
                let meta = text_of(part, "metadataJson")
                    .and_then(|text| serde_json::from_str::<Json>(&text).ok())
                    .unwrap_or(Json::Null);
                lines.push(format!(
                    "← {}: {}",
                    meta.get("name").and_then(Json::as_str).unwrap_or_default(),
                    as_audited(&text_of(part, "textValue").unwrap_or_default(), extra)
                ));
            }
            Some("AgpkFile") => lines.push(crate::assist::files::attached_line(&data.unwrap_or(Json::Null))),
            Some("AgpkReasoning") => {
                lines.push(format!("(thinking) {}", text_of(part, "textValue").unwrap_or_default()))
            }
            _ => {
                if let Some(text) = text_of(part, "textValue") {
                    lines.push(text);
                } else if let Some(data) = data {
                    lines.push(data.to_string());
                }
            }
        }
    }
    let mut out = ValueMap::default();
    out.insert("messageId".to_string(), Value::string(&message_id));
    out.insert(
        "messageSeq".to_string(),
        message.get("messageSeq").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "role".to_string(),
        Value::string(text_of(message, "role").unwrap_or_default()),
    );
    out.insert(
        "runId".to_string(),
        text_of(message, "agentRunId").map_or(Value::Null, Value::string),
    );
    out.insert(
        "createdDate".to_string(),
        message.get("createdDate").cloned().unwrap_or(Value::Null),
    );
    out.insert("text".to_string(), Value::string(cut(&lines.join("\n"))));
    Ok(Value::Map(out))
}

/// The fields of a run another user's admin without `AgentAudit` sees: no answer (`resultJson`), status reason or error
/// text, which carry what the run said.
const RUN_METADATA: &[&str] = &[
    "agentRunId",
    "conversationId",
    "agentId",
    "userId",
    "surfaceEnumId",
    "statusId",
    "pauseKindEnumId",
    "stepCount",
    "toolCallCount",
    "inputTokens",
    "cachedInputTokens",
    "outputTokens",
    "cost",
    "tier",
    "activeSeconds",
    "submittedDate",
    "startedDate",
    "endedDate",
    "errorCode",
];

/// The fields of a tool call shown without `AgentAudit`: what was called and how it ended, no arguments or results.
const CALL_METADATA: &[&str] = &[
    "toolCallId",
    "stepSeq",
    "toolName",
    "classificationEnumId",
    "statusId",
    "startedDate",
    "endedDate",
    "agentApprovalId",
];

/// A map of `fields` of `row`, keyed by [`answer_name`].
fn fields_of(row: &EntityValue, fields: &[&str]) -> Value {
    let mut map = indexmap::IndexMap::default();
    for field in fields {
        map.insert(
            answer_name(field).to_string(),
            row.get(field).cloned().unwrap_or(Value::Null),
        );
    }
    Value::Map(map)
}

/// What an answer says of the read itself.
fn said(out: &mut BTreeMap<String, Value>, read: MayRead) {
    out.insert("shown".to_string(), Value::Bool(read.shown()));
    out.insert("audited".to_string(), Value::Bool(read.audited()));
    out.insert("needsReason".to_string(), Value::Bool(read == MayRead::NeedsReason));
}

/// Why the content is not shown: `otherwise`, or what a private conversation asks.
fn why_not(read: MayRead, otherwise: &str) -> Value {
    Value::string(if read == MayRead::NeedsReason {
        SAY_WHY
    } else {
        otherwise
    })
}

fn conversation_view(facade: &EntityFacade, conversation_id: &str, reason: Reason<'_>, extra: &[String]) -> Out {
    let Some(row) = facade
        .find(run::CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .disable_authz()
        .one()?
    else {
        add_error(format!("there is no conversation {conversation_id}"));
        return Ok(BTreeMap::new());
    };
    let target = text_of(&row, "userId");
    let read = may_read(facade, target.as_deref(), Some(conversation_id), None, reason)?;
    let mut out = BTreeMap::new();
    said(&mut out, read);
    let runs = list(
        facade,
        run::RUN,
        "conversationId",
        conversation_id,
        &["submittedDate", "agentRunId"],
    )?;
    if !read.shown() {
        // who, which agent and how each run went, with no answer, reasons or error text
        out.insert(
            "runList".to_string(),
            Value::List(runs.iter().map(|run| fields_of(run, RUN_METADATA)).collect()),
        );
        out.insert(
            "reason".to_string(),
            why_not(
                read,
                "The content of another user's conversation needs the AgentAudit permission.",
            ),
        );
        return Ok(out);
    }
    out.insert("runList".to_string(), Value::List(runs.iter().map(row_map).collect()));
    let messages = list(facade, run::MESSAGE, "conversationId", conversation_id, &["messageSeq"])?;
    let lines = messages
        .iter()
        .map(|message| message_line(facade, message, extra))
        .collect::<Result<Vec<_>, _>>()?;
    out.insert("messageList".to_string(), Value::List(lines));
    out.insert("conversation".to_string(), row_map(&row));
    Ok(out)
}

fn run_view(facade: &EntityFacade, run_id: &str, reason: Reason<'_>, extra: &[String]) -> Out {
    let Some(row) = facade
        .find(run::RUN)?
        .eq("agentRunId", Value::string(run_id))
        .disable_authz()
        .one()?
    else {
        add_error(format!("there is no agent run {run_id}"));
        return Ok(BTreeMap::new());
    };
    let target = text_of(&row, "userId");
    let conversation_id = text_of(&row, "conversationId");
    let read = may_read(
        facade,
        target.as_deref(),
        conversation_id.as_deref(),
        Some(run_id),
        reason,
    )?;
    let mut out = BTreeMap::new();
    said(&mut out, read);
    let steps = list(facade, "moqui.agent.AgentRunStep", "agentRunId", run_id, &["stepSeq"])?;
    out.insert("stepList".to_string(), Value::List(steps.iter().map(row_map).collect()));
    let spent = run::spend::by_model(facade, run_id)?;
    let spent = spent.iter().map(|(model, spend)| {
        let count = |value: u64| Value::I64(i64::try_from(value).unwrap_or(i64::MAX));
        let fields = [
            ("modelId".to_string(), Value::string(model)),
            ("calls".to_string(), count(spend.calls)),
            ("inputTokens".to_string(), count(spend.input)),
            ("cachedInputTokens".to_string(), count(spend.cached)),
            ("outputTokens".to_string(), count(spend.output)),
            ("cost".to_string(), Value::Decimal(spend.cost)),
        ];
        Value::Map(fields.into_iter().collect())
    });
    out.insert("spendList".to_string(), Value::List(spent.collect()));
    let calls = list(
        facade,
        run::TOOL_CALL,
        "agentRunId",
        run_id,
        &["stepSeq", "startedDate"],
    )?;
    if !read.shown() {
        // what was called and how it ended, with no arguments or results
        let bare = calls.iter().map(|call| fields_of(call, CALL_METADATA)).collect();
        out.insert("toolCallList".to_string(), Value::List(bare));
        out.insert(
            "reason".to_string(),
            why_not(
                read,
                "The content of another user's run needs the AgentAudit permission.",
            ),
        );
        return Ok(out);
    }
    let redacted = |row: &EntityValue| Value::Map(audited_row(row, &["argumentsJson", "resultSummary"], extra));
    out.insert(
        "toolCallList".to_string(),
        Value::List(calls.iter().map(redacted).collect()),
    );
    let events = list(facade, "moqui.agent.AgentRunEvent", "agentRunId", run_id, &["eventSeq"])?;
    out.insert(
        "eventList".to_string(),
        Value::List(
            (events.iter())
                .map(|row| Value::Map(audited_row(row, &["payloadJson"], extra)))
                .collect(),
        ),
    );
    let approvals = list(
        facade,
        "moqui.agent.AgentApproval",
        "agentRunId",
        run_id,
        &["requestedDate"],
    )?;
    out.insert(
        "approvalList".to_string(),
        Value::List(
            (approvals.iter())
                .map(|row| Value::Map(audited_row(row, &APPROVAL_TEXTS, extra)))
                .collect(),
        ),
    );
    Ok(out)
}

/// A stored text, JSON mostly, as an auditor reads it: the values of secret keys and the token-shaped words replaced
/// ([`crate::usage::redact`]), and those of a screen write's credentials ([`credential_name`]), which its rows name in
/// `field`, its request has in maps by their names, and the call that proposed it by their labels. Of other text, such as
/// a screen's, the values that it names.
fn as_audited(text: &str, extra: &[String]) -> String {
    audited(text, extra, |_| {})
}

/// The arguments of a call of `tool` as an auditor reads them: [`as_audited`], and the values of the credentials among
/// the arguments themselves, as the card of its approval has them.
fn call_as_audited(text: &str, tool: &str, extra: &[String]) -> String {
    audited(text, extra, |json| hide_arguments(json, tool, extra))
}

/// The text of [`as_audited`], its JSON first as `hidden` leaves it.
fn audited(text: &str, extra: &[String], hidden: impl FnOnce(&mut Json)) -> String {
    let Ok(mut json) = serde_json::from_str::<Json>(text) else {
        return crate::tools::title::without_secrets(text, extra);
    };
    let kept = json.clone();
    hidden(&mut json);
    hide_fields(&mut json, extra);
    if json == kept {
        // its own text, as `redact` keeps what it does not change
        return crate::usage::redact(text, extra);
    }
    crate::usage::redact(&json.to_string(), extra)
}

/// What a row of a screen write says of its field: of a change, a posted value, a conflict and a fill.
const ROW_VALUES: [&str; 6] = ["original", "current", "proposed", "value", "shown", "was"];

/// The maps of a screen write, of its save and of the calls of tools whose keys are names of fields.
const FIELD_MAPS: [&str; 3] = ["fields", "parameters", "values"];

/// The map of a `screen` call whose keys are the labels or ids of elements, or their numbers (`#12`), which say nothing of
/// what the value is.
const ELEMENT_MAP: &str = "set";

fn hide(value: &mut Json) {
    if !matches!(value, Json::Null) && value != "" {
        *value = Json::String(crate::usage::REDACTED.to_string());
    }
}

/// Hides the credentials among the arguments of a call of `tool` by their names. The `key` of the `screen` tool is a key
/// press.
fn hide_arguments(arguments: &mut Json, tool: &str, extra: &[String]) {
    for (name, value) in arguments.as_object_mut().into_iter().flatten() {
        let is_press = name == "key" && tool == "screen";
        if !is_press && credential_name(name, extra) {
            hide(value);
        }
    }
}

fn hide_fields(json: &mut Json, extra: &[String]) {
    match json {
        Json::Array(items) => items.iter_mut().for_each(|item| hide_fields(item, extra)),
        Json::Object(map) => {
            let secret = (map.get("field").and_then(Json::as_str)).is_some_and(|name| credential_name(name, extra));
            let tool = (map.get("name").and_then(Json::as_str)).unwrap_or_default().to_string();
            for (key, value) in map.iter_mut() {
                if key == "arguments" {
                    hide_arguments(value, &tool, extra);
                }
                if secret && ROW_VALUES.contains(&key.as_str()) {
                    hide(value);
                } else if let (true, Json::Object(fields)) =
                    (key == ELEMENT_MAP || FIELD_MAPS.contains(&key.as_str()), &mut *value)
                {
                    let in_doubt = |name: &str| key == ELEMENT_MAP && name.starts_with('#');
                    let named = fields
                        .iter_mut()
                        .filter(|(name, _)| in_doubt(name) || credential_name(name, extra));
                    named.for_each(|(_, value)| hide(value));
                } else if let ("url" | "go", Json::String(url)) = (key.as_str(), &mut *value) {
                    *url = crate::tools::title::without_secrets(url, extra);
                }
                hide_fields(value, extra);
            }
        }
        _ => {}
    }
}

/// The JSON an approval keeps: the held request, what its card showed, and how it came out.
const APPROVAL_TEXTS: [&str; 5] = [
    "argumentsJson",
    "snapshotJson",
    "recordRefsJson",
    "previewJson",
    "resultJson",
];

/// The map of `row` with the texts in `fields` as an auditor reads them ([`as_audited`]).
fn audited_row(row: &EntityValue, fields: &[&str], extra: &[String]) -> ValueMap {
    let tool = text_of(row, "toolName").unwrap_or_default();
    fields_map(row, |name, text| {
        // before it is cut, as JSON cut short has no keys to go by
        if fields.contains(&name) && name == "argumentsJson" {
            call_as_audited(text, &tool, extra).into()
        } else if fields.contains(&name) {
            as_audited(text, extra).into()
        } else {
            text.into()
        }
    })
}

fn approval_view(facade: &EntityFacade, approval_id: &str, reason: Reason<'_>, extra: &[String]) -> Out {
    let Some(row) = facade
        .find("moqui.agent.AgentApproval")?
        .eq("agentApprovalId", Value::string(approval_id))
        .disable_authz()
        .one()?
    else {
        add_error(format!("there is no approval {approval_id}"));
        return Ok(BTreeMap::new());
    };
    let target = text_of(&row, "userId");
    let run_id = text_of(&row, "agentRunId");
    let conversation_id = match &run_id {
        Some(run_id) => run::load_run(facade, run_id)?.map(|run| run.conversation_id),
        None => None,
    };
    let read = may_read(
        facade,
        target.as_deref(),
        conversation_id.as_deref(),
        run_id.as_deref(),
        reason,
    )?;
    let mut out = BTreeMap::new();
    said(&mut out, read);
    if !read.shown() {
        out.insert(
            "reason".to_string(),
            why_not(
                read,
                "The arguments of another user's approval need the AgentAudit permission.",
            ),
        );
        return Ok(out);
    }
    let mut approval = audited_row(&row, &APPROVAL_TEXTS, extra);
    let mut view = crate::approval::ApprovalView::of(&row);
    view.snapshot = serde_json::from_str(&as_audited(&view.snapshot.to_string(), extra)).unwrap_or(Json::Null);
    let changes: Vec<String> = view
        .changes()
        .iter()
        .map(|change| format!("{}: {} → {}", change.label, change.current, change.proposed))
        .collect();
    approval.insert("summary".to_string(), Value::string(view.summary()));
    approval.insert("changesText".to_string(), Value::string(changes.join("\n")));
    let edited = view
        .snapshot
        .get("edited")
        .filter(|edited| !edited.is_null())
        .and_then(|edited| serde_json::to_string_pretty(edited).ok());
    approval.insert("editedText".to_string(), edited.map_or(Value::Null, Value::string));
    out.insert("approval".to_string(), Value::Map(approval));
    Ok(out)
}

/// `get#AgentAuditView`: the content of a conversation (its transcript and runs), a run (steps, tool calls with their
/// arguments and results, events, approvals) or an approval (arguments, snapshot, the edited arguments, preview and
/// result), for its own user or a user with `AgentAudit` (each read logged in `AgentAuditLog` with `reason`); for
/// anyone else `shown` is false and only the metadata lists come back.
fn get_audit_view(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let extra = crate::tools::title::redact_keys();
    let stated = text(parameters, "reason");
    let reason = Reason {
        stated: stated.as_deref(),
        otherwise: "System › LLM",
    };
    quietly(|| {
        if let Some(conversation_id) = text(parameters, "conversationId") {
            conversation_view(facade, &conversation_id, reason, &extra)
        } else if let Some(run_id) = text(parameters, "runId") {
            run_view(facade, &run_id, reason, &extra)
        } else if let Some(approval_id) = text(parameters, "approvalId") {
            approval_view(facade, &approval_id, reason, &extra)
        } else {
            add_error("conversationId, runId or approvalId is required");
            Ok(BTreeMap::new())
        }
    })
}

/// `cancel#AgentRun` (admin): stop any user's run, as its own Stop does; the partial answer is kept. Needs
/// `AgentAdmin`.
fn cancel_run_admin(parameters: &Parameters, _facade: &EntityFacade) -> Out {
    if !moqui_core::user::has_permission("AgentAdmin").unwrap_or(false) {
        add_error("this needs the AgentAdmin permission");
        return Ok(BTreeMap::new());
    }
    let Some(run_id) = text(parameters, "runId") else {
        add_error("runId is required");
        return Ok(BTreeMap::new());
    };
    let Some(factory) = ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory())) else {
        return Ok(BTreeMap::new());
    };
    match run::cancel_run(&factory, &run_id, None) {
        Ok(state) => Ok(BTreeMap::from([(
            "statusId".to_string(),
            Value::string(state.status_id()),
        )])),
        Err(error) => {
            moqui_core::service::util::add_caught(&error);
            Ok(BTreeMap::new())
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The call that proposed a write is audited by the same rule, and so is what the screen answered: a count is there.
    #[test]
    fn a_screen_call_is_audited_without_the_values_of_its_secrets() {
        let call = json!({"go": "/apps/x?page=2", "do": "Save",
            "set": {"API Token": "v-2", "Daily tokens": "5000", "Name": "Shop", "#7": "v-3"}});
        let hidden = crate::usage::REDACTED;
        let read: Json = serde_json::from_str(&as_audited(&call.to_string(), &[])).unwrap();
        assert_eq!(
            read,
            json!({"go": "/apps/x?page=2", "do": "Save",
                "set": {"API Token": hidden, "Daily tokens": "5000", "Name": "Shop", "#7": hidden}})
        );
        assert_eq!(
            as_audited("Name: Shop\nAPI Token: v-2", &[]),
            format!("Name: Shop\nAPI Token: {hidden}")
        );
    }

    /// The arguments of a tool go by the rule too, as on its card, in the call and in an event that has it; a key press is
    /// shown.
    #[test]
    fn a_tools_arguments_are_audited_without_the_values_of_its_secrets() {
        let hidden = crate::usage::REDACTED;
        let read = |text: String| serde_json::from_str::<Json>(&text).unwrap();
        let (given, shown) = (
            json!({"apiToken": "v-1", "signingKey": "v-2", "dailyTokens": 5000, "name": "Shop"}),
            json!({"apiToken": hidden, "signingKey": hidden, "dailyTokens": 5000, "name": "Shop"}),
        );
        assert_eq!(read(call_as_audited(&given.to_string(), "shop_store", &[])), shown);
        let event = |arguments: &Json| json!({"name": "shop_store", "arguments": arguments});
        assert_eq!(read(as_audited(&event(&given).to_string(), &[])), event(&shown));
        let press = json!({"key": "F10", "set": {"Name": "Shop"}});
        assert_eq!(read(call_as_audited(&press.to_string(), "screen", &[])), press);
        let event = json!({"name": "screen", "arguments": press});
        assert_eq!(read(as_audited(&event.to_string(), &[])), event);
    }

    /// A held write as an auditor reads it has the names of its secret fields and not their values, wherever the write keeps
    /// them, and all else as it is.
    #[test]
    fn a_held_write_is_audited_without_the_values_of_its_secrets() {
        let write = json!({"url": "/apps/x?apiToken=v-1&page=2", "fields": {"apiToken": "v-2", "name": "Shop"},
            "changes": [{"field": "apiToken", "label": "API Token", "original": "v-1", "proposed": "v-2"},
                {"field": "name", "label": "Name", "original": "", "proposed": "Shop"}],
            "posted": [{"field": "signingKey", "label": "", "value": "v-3", "origin": "hidden"}]});
        let hidden = crate::usage::REDACTED;
        let read: Json = serde_json::from_str(&as_audited(&write.to_string(), &[])).unwrap();
        assert_eq!(
            read,
            json!({"url": format!("/apps/x?apiToken={hidden}&page=2"), "fields": {"apiToken": hidden, "name": "Shop"},
                "changes": [{"field": "apiToken", "label": "API Token", "original": hidden, "proposed": hidden},
                    {"field": "name", "label": "Name", "original": "", "proposed": "Shop"}],
                "posted": [{"field": "signingKey", "label": "", "value": hidden, "origin": "hidden"}]})
        );
    }
}
