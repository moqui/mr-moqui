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
//! `present_plan` (docs/ai/Assist.md, Plans): the end of planning. `present` shows the user the plan, an approval of the
//! target kind `plan` whose hash binds its text. Approved, the conversation goes on in the mode the user chose with it
//! and the same run does the steps, each write asking as that mode says: approving a plan approves no write. Sent back
//! with feedback, the run goes on planning. `done` marks a step of the approved plan done, and `try` runs the plan's
//! service calls where nothing is kept ([`super::plan_try`]).
//!
//! A plan outlives its approval. The wait is `limits@plan-ttl-minutes`; when it runs out the run ends by saying where the
//! plan is ([`wait_ended`]), and the context of the user's next message names it ([`context_lines`]): `read` gives it and
//! `again` presents it. A plan of something else has an artifact and a file of its own, and takes the place of one that
//! was not decided only when the agent says so (`replaces`). The development tools keep a plan in a file of the user's
//! plan folder ([`PlanKeeper`]), which the user may edit meanwhile: what is in the file is what is presented, with a
//! summary and steps that say the same. An approved plan is read again in every mode, so its steps outlast a compaction.
//!
//! The plan is kept as an artifact of the conversation, of kind `plan`: its text in the first part, and in the second
//! `{summary, steps: [{text, done}], status, file, hash}`. One sent back is changed in place when its run presents it
//! again. The clients read it in `GET conversation` (`plan`) and from the events `plan.update`.
//!
//! An agent has the tool when it has Plan (`caps::PLAN`), in every mode, so its tool list does not change with the mode.

use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::{fence, EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Map, Value as Json};

use super::format::ToolError;
use super::schema::{object, Property};
use super::{caps, AgentTool, Classification, PauseKind, ToolInput, ToolOutcome, ToolSpec};
use crate::approval::mode::{self, PlanAllows};
use crate::approval::{
    self, ApprovalRequest, ApprovalStatus, ApprovalView, ChangeRow, PreviewMode, Requested, Resumed, TargetKind,
};
use crate::run::context::TurnContext;
use crate::run::{self, held, in_tx, quietly, Change, EventSink, Hold, RunRow, RunState};
use crate::{int_of, text_of};

pub const NAME: &str = "present_plan";
/// The artifact kind of a plan.
pub const KIND: &str = "plan";
const ARTIFACT: &str = "moqui.agent.AgentArtifact";
const ARTIFACT_PART: &str = "moqui.agent.AgentArtifactPart";

const TITLE_CHARS: usize = 120;
const SUMMARY_CHARS: usize = 2_000;
const STEP_CHARS: usize = 300;
const STEPS: usize = 40;
const TEXT_CHARS: usize = 40_000;
/// The plans named in a message's context.
const CONTEXT_PLANS: usize = 3;

/// Where a plan stands (`status` of its data).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// The user has it to decide, or it waits to be presented again after their feedback.
    Presented,
    /// Its wait for the user ran out.
    Expired,
    /// Another plan took its place before the user decided it.
    Superseded,
    Approved,
    /// Each of its steps is done.
    Done,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Presented => "presented",
            Status::Expired => "expired",
            Status::Superseded => "superseded",
            Status::Approved => "approved",
            Status::Done => "done",
        }
    }
}

/// A plan's file as it is now: how the user reads its name, and its text. `hash` is its SHA-256 when it is as Plan wrote
/// it, `None` when someone else changed it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanFile {
    pub file: String,
    pub hash: Option<String>,
    pub text: String,
}

/// Keeps the plans of an agent in files, where the user has a place for them: the development tools' (dev-aide), so this
/// crate knows nothing of their folders.
pub trait PlanKeeper: Send + Sync {
    /// Write `text`, the plan `title`, to its file: the one it is in (`earlier`), else a new one named from the title,
    /// never over a file Plan did not write. `None` when the user has no folder for it.
    ///
    /// # Errors
    ///
    /// What the model reads, such as that the user changed the file since.
    fn keep(
        &self,
        ctx: &TurnContext<'_>,
        title: &str,
        text: &str,
        earlier: Option<&str>,
    ) -> Result<Option<PlanFile>, ToolError>;

    /// What the agent does with `file`, the file of an approved plan, when its work is complete, in one line; `None` when
    /// there is nothing to do (it is gone, or not one to tidy away).
    fn closing(&self, factory: &ExecutionContextFactory, file: &str) -> Option<String>;
}

/// A keeper, submitted with [`submit_plan_keeper!`](crate::submit_plan_keeper).
pub struct KeeperRegistration {
    pub keeper: &'static dyn PlanKeeper,
}

inventory::collect!(KeeperRegistration);

/// Register the keeper of plan files (a static) from a linked crate.
#[macro_export]
macro_rules! submit_plan_keeper {
    ($keeper:expr) => {
        $crate::tools::submit! {
            $crate::tools::plan::KeeperRegistration { keeper: $keeper }
        }
    };
}

/// The plan in its file, when the run has the development tools and their keeper has a place for it.
fn keep(ctx: &TurnContext<'_>, title: &str, text: &str, earlier: Option<&str>) -> Result<Option<PlanFile>, ToolError> {
    if !ctx.caps.has(caps::DEV) {
        return Ok(None);
    }
    let Some(registered) = inventory::iter::<KeeperRegistration>.into_iter().next() else {
        return Ok(None);
    };
    // a local worker under a manager elsewhere writes none, also in a turn of its user's
    if let Some(refused) = crate::run::wall::refuse_write(ctx) {
        return Err(refused);
    }
    // the plan's file is what Plan may write, as a plan file of propose_edit is
    let _lifted = fence::lift();
    registered.keeper.keep(ctx, title, text, earlier)
}

/// What is left to do with the file of the conversation's approved plan once its work is complete ([`PlanKeeper::closing`]),
/// for the note that ends Plan ([`crate::run::mode_note`]).
pub(crate) fn closing(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    conversation_id: &str,
) -> Option<String> {
    let plan = match quietly(|| Stored::find(facade, conversation_id, Stored::is_approved)) {
        Ok(plan) => plan?,
        Err(error) => {
            tracing::error!("the plan of agent conversation {conversation_id} could not be read: {error}");
            return None;
        }
    };
    let file = plan.file()?;
    let registered = inventory::iter::<KeeperRegistration>.into_iter().next()?;
    registered.keeper.closing(factory, file)
}

/// What the model reads of a plan whose wait ran out.
pub(crate) const EXPIRED: &str =
    "The user did not decide on the plan in time. It is kept. When they ask to go on with \
it, read it with present_plan action read and, in Plan mode, present it as it is with action again.";

pub struct PresentPlan(ToolSpec);

impl Default for PresentPlan {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            NAME,
            "Plan mode: show the user your plan to approve, which ends planning (title, summary, steps, and text, the \
             plan in Markdown, or file, where you wrote it). After they approve, action done with step marks a step done. \
             Action try runs service tools in order where nothing is kept, and answers what each would change. Plans are \
             kept: action read gives one, approved or not; again presents one that is not decided as it is now. Before a \
             change to many records, steps that depend on each other, or one that cannot be undone, you may suggest that \
             the user turn on Plan first; only they can.",
            object(&[
                Property::optional("action", "string", "present (default), done, try, read or again"),
                Property::optional("title", "string", ""),
                Property::optional("summary", "string", "What changes, in a few lines"),
                Property::optional("steps", "array", "Each step as one line of text, in order"),
                Property::optional("text", "string", "The whole plan, in Markdown"),
                Property::optional("file", "string", "The plan's file, in place of text"),
                Property::optional("step", "integer", "done: the step's number"),
                Property::optional("plan", "string", "read, again: which plan, its id or title (the newest by default)"),
                Property::optional("replaces", "string", "present: the undecided plan, its id or title, that this one replaces"),
                Property::optional("calls", "array", "try: [{name: a tool of find_tools, parameters}]"),
            ]),
            Classification::Read,
        )
        .needs(&[caps::PLAN]);
        spec.title = "Plan".to_string();
        spec.may_pause = true;
        Self(spec)
    }
}

/// A plan as it is presented: what the approval binds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Presented {
    title: String,
    summary: String,
    steps: Vec<String>,
    text: String,
    file: Option<String>,
}

impl Presented {
    /// From the arguments of a call, or of an approval (which its user may have edited).
    fn of(args: &Json) -> Result<Self, ToolError> {
        let text = |name: &str| super::title::text(args, name).unwrap_or_default().to_string();
        let steps: Vec<String> = args
            .get("steps")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(|step| step.as_str().or_else(|| step.get("text").and_then(Json::as_str)))
            .map(|step| super::format::cut(step.trim(), STEP_CHARS))
            .filter(|step| !step.is_empty())
            .collect();
        let plan = Self {
            title: super::format::cut(&text("title"), TITLE_CHARS),
            summary: super::format::cut(&text("summary"), SUMMARY_CHARS),
            steps,
            text: text("text"),
            file: Some(text("file")).filter(|file| !file.is_empty()),
        };
        let problem = if plan.title.is_empty() || plan.summary.is_empty() || plan.steps.is_empty() {
            Some("a plan has a title, a summary and steps (a list of lines)".to_string())
        } else if plan.steps.len() > STEPS {
            Some(format!("a plan has at most {STEPS} steps; join those that go together"))
        } else if plan.text.chars().count() > TEXT_CHARS {
            Some(format!(
                "the plan's text is over {TEXT_CHARS} characters; write what the user decides on"
            ))
        } else {
            None
        };
        match problem {
            Some(problem) => Err(ToolError::new("bad_plan", format!("Nothing was shown: {problem}."))),
            None => Ok(plan),
        }
    }

    fn args(&self) -> Json {
        json!({"title": self.title, "summary": self.summary, "steps": self.steps, "text": self.text, "file": self.file})
    }

    /// The plan as the rows of a card that does not draw a plan.
    fn rows(&self) -> Vec<ChangeRow> {
        let row = |label: String, text: &str| ChangeRow {
            field: label.clone(),
            label,
            current: String::new(),
            proposed: text.to_string(),
            ..ChangeRow::default()
        };
        let steps = self.steps.iter().enumerate();
        std::iter::once(row("Summary".to_string(), &self.summary))
            .chain(steps.map(|(at, step)| row(format!("Step {}", at + 1), step)))
            .collect()
    }

    /// The plan as a document of its own, for its file: its text with what the text does not say of it.
    fn document(&self) -> String {
        let text = self.text.trim();
        let mut out = String::new();
        if !text.starts_with("# ") {
            out.push_str(&format!("# {}\n\n", self.title));
        }
        if !text.contains(&self.summary) {
            let (heading, rest) = match text.strip_prefix("# ").and_then(|rest| rest.split_once('\n')) {
                Some((heading, rest)) => (format!("# {heading}\n\n"), rest.trim_start()),
                None => (String::new(), text),
            };
            out.push_str(&format!("{heading}{}\n\n{rest}", self.summary));
        } else {
            out.push_str(text);
        }
        if !self.steps.iter().all(|step| text.contains(step.as_str())) {
            out.push_str(&format!("\n\n## Steps\n\n{}", self.numbered()));
        }
        out.trim_end().to_string() + "\n"
    }

    fn numbered(&self) -> String {
        self.steps
            .iter()
            .enumerate()
            .map(|(at, step)| format!("{}. {step}", at + 1))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// The text of a plan's file: one Plan wrote in this conversation, named as `propose_edit` answered it.
fn file_text(ctx: &TurnContext<'_>, file: &str) -> Result<String, ToolError> {
    let written = mode::files_written(ctx);
    let known: Vec<&str> = written.iter().filter_map(|entry| entry["file"].as_str()).collect();
    if !known.contains(&file) {
        let names = if known.is_empty() {
            "none yet".to_string()
        } else {
            known.join(", ")
        };
        return Err(ToolError::new(
            "bad_plan",
            format!("{file} is not a file Plan wrote here ({names}). Write it first, or give the plan's text."),
        ));
    }
    let unread = |error: String| ToolError::new("bad_plan", format!("{file} could not be read: {error}"));
    if file.contains("://") {
        return super::apps::factory()
            .map_err(|_| unread("there is no server context".to_string()))?
            .resource()
            .location_text(file)
            .map_err(|error| unread(error.to_string()));
    }
    std::fs::read_to_string(file).map_err(|error| unread(error.to_string()))
}

/// The plan's file as it is now: its text, and its hash when it is as Plan wrote it.
fn file_now(ctx: &TurnContext<'_>, file: &str) -> Result<PlanFile, ToolError> {
    let text = file_text(ctx, file)?;
    let hash = {
        use sha2::{Digest, Sha256};
        moqui_lib::codec::hex_encode(&Sha256::digest(text.as_bytes()))
    };
    let own = mode::files_written(ctx)
        .iter()
        .any(|entry| entry["file"] == json!(file) && entry["hash"] == json!(hash));
    Ok(PlanFile {
        file: file.to_string(),
        hash: own.then_some(hash),
        text,
    })
}

/// The files the plans of a conversation are kept in, each `{file, hash}`.
pub(crate) fn files_of(facade: &EntityFacade, conversation_id: &str) -> Result<Vec<Json>, Error> {
    let ids: Vec<Value> = facade
        .find(ARTIFACT)?
        .eq("conversationId", Value::string(conversation_id))
        .eq("artifactKind", Value::string(KIND))
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter_map(|row| text_of(row, "agentArtifactId"))
        .map(Value::string)
        .collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(facade
        .find(ARTIFACT_PART)?
        .condition(moqui_db::sql::Condition::is_in("agentArtifactId", ids))
        .eq("partSeq", Value::I64(2))
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter_map(|row| text_of(row, "dataJson"))
        .filter_map(|text| serde_json::from_str::<Json>(&text).ok())
        .filter(|data| data["file"].is_string())
        .map(|data| json!({"file": data["file"], "hash": data["hash"]}))
        .collect())
}

/// A plan as stored.
#[derive(Clone, Debug)]
struct Stored {
    artifact_id: String,
    title: String,
    run_id: String,
    version: i64,
    text: String,
    data: Map<String, Json>,
    updated: Option<i64>,
}

impl Stored {
    /// The conversation's plans that `wanted` takes, the last changed first, at most `limit`.
    fn list(
        facade: &EntityFacade,
        conversation_id: &str,
        limit: usize,
        wanted: impl Fn(&Self) -> bool,
    ) -> Result<Vec<Self>, Error> {
        let found = facade
            .find(ARTIFACT)?
            .eq("conversationId", Value::string(conversation_id))
            .eq("artifactKind", Value::string(KIND))
            .order_by("lastUpdatedDate", true)
            .order_by("agentArtifactId", true)
            .disable_authz()
            .list()?;
        let mut plans = Vec::new();
        for row in found.values() {
            if plans.len() == limit {
                break;
            }
            let plan = Self::of(facade, row)?;
            if wanted(&plan) {
                plans.push(plan);
            }
        }
        Ok(plans)
    }

    /// The plan last changed of those `wanted` takes.
    fn find(
        facade: &EntityFacade,
        conversation_id: &str,
        wanted: impl Fn(&Self) -> bool,
    ) -> Result<Option<Self>, Error> {
        Ok(Self::list(facade, conversation_id, 1, wanted)?.pop())
    }

    fn of(facade: &EntityFacade, row: &EntityValue) -> Result<Self, Error> {
        let artifact_id = text_of(row, "agentArtifactId").unwrap_or_default();
        let part = |seq: i64, field: &str| -> Result<Option<String>, Error> {
            Ok(facade
                .find(ARTIFACT_PART)?
                .eq("agentArtifactId", Value::string(&artifact_id))
                .eq("partSeq", Value::I64(seq))
                .disable_authz()
                .one()?
                .and_then(|row| text_of(&row, field)))
        };
        Ok(Self {
            title: text_of(row, "artifactName").unwrap_or_default(),
            run_id: text_of(row, "agentRunId").unwrap_or_default(),
            version: int_of(row, "versionNum").unwrap_or(1),
            text: part(1, "textValue")?.unwrap_or_default(),
            data: part(2, "dataJson")?
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default(),
            updated: row.get("lastUpdatedDate").and_then(crate::millis_of),
            artifact_id,
        })
    }

    /// Whether `name` names it: its id, its title, or its file.
    fn is_named(&self, name: &str) -> bool {
        self.artifact_id == name || self.title.eq_ignore_ascii_case(name) || self.file() == Some(name)
    }

    /// Approved, its steps done or not.
    fn is_approved(&self) -> bool {
        [Status::Approved, Status::Done]
            .iter()
            .any(|status| self.status() == status.as_str())
    }

    fn steps(&self) -> Vec<Json> {
        self.data
            .get("steps")
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default()
    }

    fn status(&self) -> &str {
        self.data.get("status").and_then(Json::as_str).unwrap_or_default()
    }

    /// The user has not decided on it.
    fn is_open(&self) -> bool {
        [Status::Presented, Status::Expired]
            .iter()
            .any(|status| self.status() == status.as_str())
    }

    fn file(&self) -> Option<&str> {
        self.data.get("file").and_then(Json::as_str)
    }

    /// As a client reads it.
    fn to_json(&self) -> Json {
        json!({
            "artifactId": self.artifact_id,
            "runId": self.run_id,
            "title": self.title,
            "version": self.version,
            "summary": self.data.get("summary"),
            "steps": self.data.get("steps"),
            "status": self.status(),
            "file": self.data.get("file"),
            "text": self.text,
            "updatedDate": self.updated,
        })
    }

    /// The payload of `plan.update`.
    fn event(&self) -> Json {
        json!({"artifactId": self.artifact_id, "version": self.version, "title": self.title, "status": self.status(),
            "steps": self.data.get("steps"), "file": self.file()})
    }

    /// Write it, in the transaction in place: a new row with no `artifact_id`.
    fn store(&mut self, facade: &EntityFacade, conversation_id: &str) -> Result<(), Error> {
        let now = run::stamp(run::now_millis());
        let is_new = self.artifact_id.is_empty();
        let mut row = if is_new {
            let mut row = facade.make_value(ARTIFACT)?;
            row.set_sequenced_id_primary(facade)?;
            row.set("conversationId", Value::string(conversation_id));
            row.set("artifactKind", Value::string(KIND));
            row.set("createdDate", now.clone());
            self.artifact_id = text_of(&row, "agentArtifactId").unwrap_or_default();
            row
        } else {
            facade
                .find(ARTIFACT)?
                .eq("agentArtifactId", Value::string(&self.artifact_id))
                .for_update(true)
                .disable_authz()
                .one()?
                .ok_or_else(|| Error::new(format!("there is no plan {}", self.artifact_id)))?
        };
        row.set("agentRunId", Value::string(&self.run_id));
        row.set("artifactName", Value::string(&self.title));
        row.set("versionNum", Value::I64(self.version));
        row.set("lastUpdatedDate", now);
        if is_new {
            row.create(facade)?;
        } else {
            row.update(facade)?;
        }
        for (seq, kind, field, value) in [
            (1, "AgpkText", "textValue", self.text.clone()),
            (2, "AgpkData", "dataJson", Json::Object(self.data.clone()).to_string()),
        ] {
            let mut part = facade.make_value(ARTIFACT_PART)?;
            part.set("agentArtifactId", Value::string(&self.artifact_id));
            part.set("partSeq", Value::I64(seq));
            part.set("partKindEnumId", Value::string(kind));
            part.set(field, Value::string(value));
            if seq == 1 {
                part.set("mediaType", Value::string("text/markdown"));
            }
            if is_new {
                part.create(facade)?;
            } else {
                part.update(facade)?;
            }
        }
        Ok(())
    }
}

/// The conversation's newest plan as `GET conversation` answers it; null when it has none.
pub(crate) fn of_conversation(facade: &EntityFacade, conversation_id: &str) -> Json {
    let current = |plan: &Stored| plan.status() != Status::Superseded.as_str();
    match quietly(|| Stored::find(facade, conversation_id, current)) {
        Ok(plan) => plan.map_or(Json::Null, |plan| plan.to_json()),
        Err(error) => {
            tracing::error!("the plan of agent conversation {conversation_id} could not be read: {error}");
            Json::Null
        }
    }
}

/// The conversation's plans the user has not decided, those the agent can present again, as `GET conversation` answers
/// them.
pub(crate) fn open_of_conversation(facade: &EntityFacade, conversation_id: &str) -> Json {
    quietly(|| Stored::list(facade, conversation_id, CONTEXT_PLANS, Stored::is_open)).map_or_else(
        |error| {
            tracing::error!("the plans of agent conversation {conversation_id} could not be read: {error}");
            json!([])
        },
        |plans| plans.iter().map(Stored::to_json).collect(),
    )
}

/// The plans of the conversation there is something left to do with, as lines of the next message's context: those the
/// user has not decided, and the approved one whose steps are not all done.
pub(crate) fn context_lines(facade: &EntityFacade, conversation_id: &str) -> Vec<String> {
    let left = |plan: &Stored| plan.is_open() || plan.status() == Status::Approved.as_str();
    let plans = quietly(|| Stored::list(facade, conversation_id, CONTEXT_PLANS, left)).unwrap_or_else(|error| {
        tracing::error!("the plans of agent conversation {conversation_id} could not be read: {error}");
        Vec::new()
    });
    let line = |plan: Stored| {
        let place = plan.file().map(|file| format!(" in {file}")).unwrap_or_default();
        let named = format!("\"{}\" ({}){place}", plan.title, plan.artifact_id);
        if plan.is_open() {
            return format!(
                "plan not decided: {named}; present_plan action read gives it, and in Plan mode again presents it"
            );
        }
        let steps = plan.steps();
        let done = steps.iter().filter(|step| step["done"] == json!(true)).count();
        format!(
            "plan approved: {named}, {done} of {} steps done; present_plan action read gives it",
            steps.len()
        )
    };
    plans.into_iter().map(line).collect()
}

/// The artifact of the plan an approval is of.
fn artifact_of(view: &ApprovalView) -> Option<&str> {
    view.snapshot["plan"]["artifactId"].as_str()
}

/// The wait of `run` for its plan ran out: the plan is kept as expired, the conversation keeps its mode, and the run is
/// Completed with a message of the agent's that says where the plan is, with no model call. With a message of the user's
/// waiting for the run it goes on instead, to answer it. Out: whether it waited for a plan.
///
/// # Errors
///
/// Returns an error when the rows cannot be read or written.
pub(crate) fn wait_ended(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    run: &RunRow,
) -> Result<bool, Error> {
    let Some(view) = run
        .pause_ref
        .as_deref()
        .filter(|_| run.pause_kind == Some(PauseKind::Approval))
        .map(|id| approval::load(facade, id))
        .transpose()?
        .flatten()
        .filter(|view| view.target_kind == TargetKind::Plan)
    else {
        return Ok(false);
    };
    let mut sink = EventSink::new(factory, facade, &run.run_id, &run.user_id);
    let goes_on = in_tx(facade, || {
        held(facade, &run.run_id, sink.holder(), Hold::LeaseOrNone)?;
        approval::expire_plan(facade, &mut sink, &view)?;
        let mut place = "It is in this conversation.".to_string();
        let waited = artifact_of(&view);
        let its = |plan: &Stored| plan.is_open() && Some(plan.artifact_id.as_str()) == waited;
        if let Some(mut plan) = Stored::find(facade, &run.conversation_id, its)? {
            plan.data.insert("status".to_string(), json!(Status::Expired.as_str()));
            plan.store(facade, &run.conversation_id)?;
            if let Some(file) = plan.file() {
                place = format!("It is in {file}, where you can read and change it.");
            }
            sink.emit("plan.update", plan.event());
        }
        if run::step::open_inputs(facade, &run.run_id)?
            .iter()
            .any(|input| input.kind == "message")
        {
            run::add_input(
                facade,
                &run.run_id,
                &run.user_id,
                "AgikDecision",
                "expired",
                Some(&json!({"approvalId": view.approval_id, "decision": "expire"})),
                None,
            )?;
            sink.flush()?;
            return Ok(true);
        }
        let title = view.args["title"].as_str().unwrap_or_default();
        let text = format!(
            "The plan \"{title}\" waited for your approval and its time ran out, so nothing was changed. {place} Say \
             \"go on with the plan\" to get it to approve again, or say what to change."
        );
        let unleased = || Change::default().unleased();
        run::transition(facade, &mut sink, &run.run_id, RunState::Working, &unleased())?;
        run::step::close_open_calls_with(facade, &run.run_id, &mut sink, EXPIRED)?;
        let message_id = run::step::append_message(
            facade,
            &run.conversation_id,
            Some(&run.run_id),
            "assistant",
            None,
            None,
            &[run::step::Part::text(&text)],
            None,
            None,
        )?;
        sink.emit("message.start", json!({"messageId": message_id, "role": "assistant"}));
        sink.emit(
            "text.chunk",
            json!({"messageId": message_id, "part": 1, "offset": 0, "text": text}),
        );
        sink.emit(
            "part.done",
            json!({"messageId": message_id, "part": 1, "length": text.chars().count()}),
        );
        let ended = Change {
            reason: Some("plan_expired".to_string()),
            result: Some(json!({"text": text, "messageId": message_id})),
            ..unleased()
        };
        run::transition(facade, &mut sink, &run.run_id, RunState::Completed, &ended)?;
        Ok(false)
    })?;
    if goes_on {
        run::resume_paused(factory, facade, &run.run_id)?;
    } else {
        run::engine(factory).forget(&run.run_id);
    }
    Ok(true)
}

fn unavailable() -> ToolError {
    ToolError::new(
        "unavailable",
        "The plan could not be kept now, so nothing was shown; try again.",
    )
}

/// Change the conversation's plan that `wanted` takes with `change` (given `None` when there is none, it may make one)
/// while this node holds the run, and tell the clients (`plan.update`).
fn change(
    ctx: &mut TurnContext<'_>,
    wanted: impl Fn(&Stored) -> bool,
    change: impl FnOnce(Option<Stored>) -> Result<Stored, ToolError>,
) -> Result<Stored, ToolError> {
    let (Some(run), Some(facade)) = (ctx.run, crate::skills::facade()) else {
        return Err(ToolError::new("no_run", "A plan is presented only in a run."));
    };
    let holder = ctx.events.holder().clone();
    // the plan is the run's bookkeeping, as an approval is: a read tool's fence lifts for it
    let _lifted = fence::lift();
    let stored = quietly(|| {
        in_tx(&facade, || {
            held(&facade, &run.run_id, &holder, Hold::Lease)?;
            let mut plan = match change(Stored::find(&facade, &run.conversation_id, wanted)?) {
                Ok(plan) => plan,
                Err(refused) => return Ok(Err(refused)),
            };
            plan.store(&facade, &run.conversation_id)?;
            Ok(Ok(plan))
        })
    });
    let plan = stored.map_err(|error| {
        tracing::error!("the plan of agent run {} could not be stored: {error}", run.run_id);
        unavailable()
    })??;
    ctx.events.emit("plan.update", plan.event());
    Ok(plan)
}

/// The data of a plan as presented, its steps not done.
fn data_of(plan: &Presented, status: Status, hash: Option<&str>) -> Map<String, Json> {
    let steps: Vec<Json> = plan
        .steps
        .iter()
        .map(|step| json!({"text": step, "done": false}))
        .collect();
    Map::from_iter([
        ("summary".to_string(), json!(plan.summary)),
        ("steps".to_string(), Json::Array(steps)),
        ("status".to_string(), json!(status.as_str())),
        ("file".to_string(), json!(plan.file)),
        ("hash".to_string(), json!(hash)),
    ])
}

/// The run before this one, when its user sent a plan back there and said nothing more: the agent asks what they want
/// changed, and its question may end that run, so the plan of this one is that plan, changed.
fn asked_in(ctx: &TurnContext<'_>) -> Option<String> {
    let (run, facade) = (ctx.run?, crate::skills::facade()?);
    let read = || -> Result<Option<String>, Error> {
        let runs = facade
            .find(run::RUN)?
            .eq("conversationId", Value::string(&run.conversation_id))
            .order_by("submittedDate", true)
            .order_by("agentRunId", true)
            .limit(2)
            .disable_authz()
            .list()?;
        let before = runs.values().iter().filter_map(|row| text_of(row, "agentRunId"));
        let Some(before) = before.into_iter().find(|id| *id != run.run_id) else {
            return Ok(None);
        };
        let decided = facade
            .find(approval::APPROVAL)?
            .eq("agentRunId", Value::string(&before))
            .eq("targetKind", Value::string(TargetKind::Plan.as_str()))
            .order_by("requestedDate", true)
            .limit(1)
            .disable_authz()
            .list()?;
        let asked = decided.values().first().is_some_and(|row| {
            let view = ApprovalView::of(row);
            view.status == ApprovalStatus::Rejected && view.feedback.is_none_or(|text| text.trim().is_empty())
        });
        Ok(asked.then_some(before))
    };
    quietly(read).unwrap_or_else(|error| {
        tracing::error!(
            "the plan sent back before agent run {} could not be read: {error}",
            run.run_id
        );
        None
    })
}

/// A plan is presented only in Plan.
fn planning(ctx: &TurnContext<'_>) -> Result<(), ToolError> {
    if mode::planning(ctx) {
        Ok(())
    } else {
        Err(ToolError::new(
            "not_planning",
            "Plan mode is not on, so there is no plan to approve: do the work as the mode you are in says. Only the \
             user can turn Plan on.",
        ))
    }
}

/// The plan of the run's conversation that `name` names, else the one last changed, of those `wanted` takes.
fn pick(
    ctx: &TurnContext<'_>,
    name: Option<&str>,
    wanted: impl Fn(&Stored) -> bool,
    none: &str,
) -> Result<Stored, ToolError> {
    let (Some(run), Some(facade)) = (ctx.run, crate::skills::facade()) else {
        return Err(unavailable());
    };
    let named = |plan: &Stored| wanted(plan) && name.is_none_or(|name| plan.is_named(name));
    quietly(|| Stored::find(&facade, &run.conversation_id, named))
        .map_err(|error| {
            tracing::error!("the plan of agent run {} could not be read: {error}", run.run_id);
            unavailable()
        })?
        .ok_or_else(|| match name {
            Some(name) => ToolError::new("no_plan", format!("{none} named {name}.")),
            None => ToolError::new("no_plan", format!("{none}.")),
        })
}

const NONE_WAITS: &str = "No plan waits for the user in this conversation";

/// The text of `stored`'s file as it is now, when it has one that is still there.
fn text_now(ctx: &TurnContext<'_>, stored: &Stored) -> Option<String> {
    stored.file().and_then(|file| file_text(ctx, file).ok())
}

/// Whether `stored`'s file says something else than it did when it was presented: its summary and steps are the old ones.
fn was_edited(stored: &Stored, now: &str) -> bool {
    let plain = |text: &str| text.replace("\r\n", "\n").trim().to_string();
    plain(now) != plain(&stored.text)
}

/// `again`: a plan that waits is presented as it is now. One whose file was edited needs a summary and steps that say
/// what it says now, which only `present` gives.
fn again(ctx: &mut TurnContext<'_>, args: &Json) -> Result<ToolOutcome, ToolError> {
    planning(ctx)?;
    let stored = pick(ctx, super::title::text(args, "plan"), Stored::is_open, NONE_WAITS)?;
    let now = text_now(ctx, &stored);
    if let (Some(file), Some(_)) = (stored.file(), now.as_deref().filter(|now| was_edited(&stored, now))) {
        return Err(ToolError::new(
            "plan_edited",
            format!(
                "Nothing was shown: {file} was edited since the plan was presented. Read it (action read), then present \
                 it with file {file} and a title, a summary and steps that say what it says now."
            ),
        ));
    }
    let plan = Presented {
        title: stored.title.clone(),
        summary: stored.data["summary"].as_str().unwrap_or_default().to_string(),
        steps: stored
            .steps()
            .iter()
            .filter_map(|step| step["text"].as_str())
            .map(str::to_string)
            .collect(),
        // a file that is gone is written again from the plan as it was
        file: now.is_some().then(|| stored.file().map(str::to_string)).flatten(),
        text: stored.text.clone(),
    };
    show(ctx, plan, Some(stored), None)
}

/// `present`: a plan as the call gives it. It is the one before, changed, when that was sent back in this run or is in the
/// file it names; any other is a plan of its own, and the undecided one it `replaces`, if any, is superseded.
fn present(ctx: &mut TurnContext<'_>, args: &Json) -> Result<ToolOutcome, ToolError> {
    planning(ctx)?;
    let mut plan = Presented::of(args)?;
    if let Some(file) = &plan.file {
        // by its file name alone too
        plan.file = mode::file_named(&mode::files_written(ctx), file).or_else(|| plan.file.clone());
    }
    let replaces = super::title::text(args, "replaces")
        .map(|name| pick(ctx, Some(name), Stored::is_open, NONE_WAITS))
        .transpose()?;
    let run_id = ctx.run.map(|run| run.run_id.clone()).unwrap_or_default();
    let asked_in = asked_in(ctx);
    let same = |stored: &Stored| {
        let here = stored.run_id == run_id || asked_in.as_deref() == Some(stored.run_id.as_str());
        let sent_back = here && stored.status() == Status::Presented.as_str();
        let its_file = plan.file.is_some() && stored.file() == plan.file.as_deref();
        stored.is_open() && (its_file || sent_back)
    };
    let target = pick(ctx, None, same, NONE_WAITS).ok();
    let replaces = replaces.filter(|old| {
        target
            .as_ref()
            .is_none_or(|target| target.artifact_id != old.artifact_id)
    });
    show(ctx, plan, target, replaces)
}

/// `read`: a plan as it is now, approved or not, in every mode.
fn read(ctx: &TurnContext<'_>, args: &Json) -> Result<ToolOutcome, ToolError> {
    let name = super::title::text(args, "plan");
    // by default the one there is something left to do with
    let wanted = |plan: &Stored| name.is_some() || plan.is_open() || plan.status() == Status::Approved.as_str();
    let stored = pick(ctx, name, wanted, "There is no plan to go on with in this conversation")?;
    let now = text_now(ctx, &stored);
    let mut text = format!("# {} ({}, {})\n\n", stored.title, stored.artifact_id, stored.status());
    let edited = now.as_deref().filter(|now| was_edited(&stored, now));
    let steps: Vec<String> = stored
        .steps()
        .iter()
        .enumerate()
        .map(|(at, step)| {
            let done = if step["done"] == json!(true) { " (done)" } else { "" };
            format!("{}. {}{done}", at + 1, step["text"].as_str().unwrap_or_default())
        })
        .collect();
    if let (Some(file), Some(now)) = (stored.file(), edited) {
        if !stored.is_open() {
            text.push_str(&format!("Its steps, as approved:\n{}\n\n", steps.join("\n")));
        }
        text.push_str(&format!(
            "{file} was edited since the plan was presented. It says now:\n{now}"
        ));
        if stored.is_open() {
            text.push_str(
                "\n\nTo present it, give present_plan its file with a title, a summary and steps that say what it says now.",
            );
        }
        return Ok(ToolOutcome::text(text));
    }
    text.push_str(&format!(
        "{}\n\n{}",
        stored.data["summary"].as_str().unwrap_or_default(),
        steps.join("\n")
    ));
    match (stored.file(), now.is_some()) {
        (Some(file), true) => text.push_str(&format!("\n\nIn {file}:\n{}", stored.text)),
        (Some(gone), false) => text.push_str(&format!(
            "\n\nIts file {gone} is not there any more; it said:\n{}",
            stored.text
        )),
        (None, _) if !stored.text.is_empty() => text.push_str(&format!("\n\n{}", stored.text)),
        (None, _) => {}
    }
    Ok(ToolOutcome::text(text))
}

/// The plan is kept, as `target` changed or as one of its own, in its file where there is a place for one, and its
/// approval asked. `replaces` is superseded by it.
fn show(
    ctx: &mut TurnContext<'_>,
    mut plan: Presented,
    target: Option<Stored>,
    replaces: Option<Stored>,
) -> Result<ToolOutcome, ToolError> {
    let mut hash = None;
    if let Some(file) = &plan.file {
        let now = file_now(ctx, file)?;
        hash = now.hash;
        plan = Presented::of(&Presented { text: now.text, ..plan }.args())?;
    } else {
        let earlier = target.as_ref().and_then(Stored::file);
        if let Some(kept) = keep(ctx, &plan.title, &plan.document(), earlier)? {
            plan.text = kept.text;
            plan.file = Some(kept.file);
            hash = kept.hash;
        }
    }
    let run_id = ctx.run.map(|run| run.run_id.clone()).unwrap_or_default();
    if let Some(old) = &replaces {
        let its = |plan: &Stored| plan.artifact_id == old.artifact_id;
        change(ctx, its, |stored| {
            let mut stored = stored.ok_or_else(unavailable)?;
            stored
                .data
                .insert("status".to_string(), json!(Status::Superseded.as_str()));
            Ok(stored)
        })?;
    }
    let its = |plan: &Stored| {
        target
            .as_ref()
            .is_some_and(|target| target.artifact_id == plan.artifact_id)
    };
    let stored = change(ctx, its, |open| {
        Ok(Stored {
            version: open.as_ref().map_or(1, |open| open.version + 1),
            artifact_id: open.map(|open| open.artifact_id).unwrap_or_default(),
            title: plan.title.clone(),
            run_id: run_id.clone(),
            text: plan.text.clone(),
            data: data_of(&plan, Status::Presented, hash.as_deref()),
            updated: None,
        })
    })?;
    let next: Vec<&str> = mode::offered(ctx.agent)
        .into_iter()
        .filter(|mode| *mode != mode::Mode::Plan)
        .map(mode::Mode::as_str)
        .collect();
    let request = ApprovalRequest {
        target_kind: TargetKind::Plan,
        target_name: format!("plan {}", stored.artifact_id),
        classification: Classification::Read,
        args: plan.args(),
        summary: format!("Plan: {}", plan.title),
        changes: plan.rows(),
        snapshot: json!({"artifactId": stored.artifact_id, "next": next}),
        preview: PreviewMode::None,
        plan_allows: Some(PlanAllows::Plan),
        ..ApprovalRequest::default()
    };
    Ok(match approval::request(ctx, &request) {
        Requested::Pause(pause) => ToolOutcome::Pause(pause),
        Requested::Refused(why) | Requested::Denied(why) => ToolOutcome::Failed(why),
        // a plan is the user's to approve, never a policy's
        Requested::Approved(_) => {
            ToolError::new("not_allowed", "A plan is approved by the user, who is not here.").outcome()
        }
    })
}

/// The user approved the plan (as they may have edited it): the run goes on with it.
fn approved(ctx: &mut TurnContext<'_>, view: &ApprovalView) -> ToolOutcome {
    if let Err(why) = approval::begin(ctx, &view.approval_id, &view.args) {
        return ToolOutcome::text(why);
    }
    let edited = view.snapshot["edited"] == json!(true);
    let kept = Presented::of(&view.args).and_then(|plan| {
        // the user's edits of the card go to its file too, unless the file was changed as well
        let file = plan.file.as_deref().filter(|_| edited);
        let hash = file.and_then(|file| keep(ctx, &plan.title, &plan.text, Some(file)).ok().flatten()?.hash);
        let its = |stored: &Stored| Some(stored.artifact_id.as_str()) == artifact_of(view);
        change(ctx, its, |stored| {
            let mut stored = stored.ok_or_else(unavailable)?;
            stored.title.clone_from(&plan.title);
            stored.text.clone_from(&plan.text);
            let hash = hash.or_else(|| stored.data.get("hash").and_then(Json::as_str).map(str::to_string));
            stored.data = data_of(&plan, Status::Approved, hash.as_deref());
            Ok(stored)
        })
        .map(|stored| (plan, stored))
    });
    let (plan, stored) = match kept {
        Ok(kept) => kept,
        Err(error) => {
            approval::finish(ctx, &view.approval_id, false, &json!({"error": error.instruction}));
            return error.outcome();
        }
    };
    approval::finish(ctx, &view.approval_id, true, &json!({"artifactId": stored.artifact_id}));
    let mut text = format!(
        "The user approved the plan{}. Go on and do its steps in order; it approves no write by itself: each goes as the \
         mode you are in says. After each step call {NAME} with action done and the step's number.\n{}",
        if edited { ", which they edited" } else { "" },
        plan.numbered()
    );
    // the model wrote the text of its own plan: it needs it again only when the user changed it, on the card or in the file
    let file_changed = plan.file.is_some() && stored.data.get("hash").is_none_or(Json::is_null);
    if edited || file_changed {
        text.push_str(&format!("\n\nThe plan as approved:\n{}", plan.text));
    }
    if let Some(file) = plan.file.as_deref() {
        if file_text(ctx, file).is_ok_and(|now| now.trim() != plan.text.trim()) {
            text.push_str(&format!(
                "\n\n{file} was changed since you presented it: read it before you begin."
            ));
        }
    }
    ToolOutcome::text(text)
}

/// `done`: step `number` of the approved plan is done.
fn done(ctx: &mut TurnContext<'_>, args: &Json) -> Result<ToolOutcome, ToolError> {
    let number = args
        .get("step")
        .and_then(Json::as_u64)
        .and_then(|step| usize::try_from(step).ok());
    let mut said = String::new();
    change(ctx, Stored::is_approved, |stored| {
        let mut stored = stored
            .ok_or_else(|| ToolError::new("no_plan", "No plan is approved here, so there is no step to mark."))?;
        let mut steps = stored.steps();
        let count = steps.len();
        let at = number
            .filter(|number| (1..=count).contains(number))
            .ok_or_else(|| ToolError::new("no_step", format!("step is the number of a step, 1 to {count}.")))?;
        steps[at - 1]["done"] = json!(true);
        let next = steps.iter().position(|step| step["done"] != json!(true));
        said = match next {
            Some(next) => format!(
                "Step {at} of {count} is marked done. Next is step {}: {}",
                next + 1,
                steps[next]["text"].as_str().unwrap_or_default()
            ),
            None => format!("Step {at} is marked done, and so is the plan: each of its {count} steps is."),
        };
        let status = if next.is_none() { Status::Done } else { Status::Approved };
        stored.data.insert("status".to_string(), json!(status.as_str()));
        stored.data.insert("steps".to_string(), Json::Array(steps));
        Ok(stored)
    })?;
    Ok(ToolOutcome::text(said))
}

/// Whether the user's edits of a plan on its card read as a plan, of the same file: checked before the decision, which
/// would end Plan.
///
/// # Errors
///
/// Why they do not, for the user.
pub(crate) fn check_edit(presented: &Json, edited: &Json) -> Result<(), String> {
    Presented::of(edited).map_err(|error| {
        error
            .instruction
            .replace("Nothing was shown", "The plan was not approved")
    })?;
    if super::title::text(presented, "file") != super::title::text(edited, "file") {
        return Err("The plan was not approved: its file cannot be changed here.".to_string());
    }
    Ok(())
}

/// What the model reads when the user sent the plan back, with Plan on or turned off meanwhile.
fn sent_back_text(feedback: Option<&str>, planning: bool) -> String {
    match (feedback.map(str::trim).filter(|text| !text.is_empty()), planning) {
        (Some(feedback), true) => format!(
            "The user did not approve the plan yet and Plan is still on. Change the plan as they say, look again where \
             you need to, and present it again: {feedback}"
        ),
        (Some(feedback), false) => format!(
            "The user did not approve the plan and turned Plan off, so do not present it again. Do as they say, each \
             write asking them: {feedback}"
        ),
        (None, true) => {
            "The user did not approve the plan and said nothing more. Ask what they want changed; Plan is still on."
                .to_string()
        }
        (None, false) => {
            "The user did not approve the plan, said nothing more and turned Plan off. Ask what they want instead."
                .to_string()
        }
    }
}

impl AgentTool for PresentPlan {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        match super::title::text(args, "action") {
            Some("done") => args.get("step").map(|step| format!("step {step} done")),
            Some("try") => {
                let calls = args.get("calls").and_then(Json::as_array)?;
                Some(format!("try {}", super::title::counted(calls.len(), "call")))
            }
            _ => super::title::text(args, "title").map(str::to_string),
        }
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let outcome = match super::title::text(&args, "action").unwrap_or("present") {
            "present" => present(ctx, &args),
            "done" => done(ctx, &args),
            "try" => super::plan_try::run(ctx, &args),
            "read" => read(ctx, &args),
            "again" => again(ctx, &args),
            other => Err(ToolError::new(
                "bad_action",
                format!("{other} is not an action: present, done, try, read or again."),
            )),
        };
        outcome.unwrap_or_else(|error| error.outcome())
    }

    fn resume(&self, ctx: &mut TurnContext<'_>, _args: Json, _input: &ToolInput) -> ToolOutcome {
        let view = match approval::for_call(ctx) {
            Ok(Some(view)) => view,
            Ok(None) => return ToolOutcome::Failed("the plan has no approval to go on with".to_string()),
            Err(error) => return ToolOutcome::Failed(format!("the plan's approval could not be read: {error}")),
        };
        if view.status == ApprovalStatus::Rejected {
            return ToolOutcome::text(sent_back_text(view.feedback.as_deref(), mode::planning(ctx)));
        }
        match approval::resumed(&view) {
            Ok(Resumed::Approved) => approved(ctx, &view),
            Ok(Resumed::Waiting(pause)) => ToolOutcome::Pause(pause),
            Ok(Resumed::Done(text) | Resumed::HandedOff(text)) => ToolOutcome::text(text),
            Err(error) => ToolOutcome::Failed(format!("the plan's approval could not be read: {error}")),
        }
    }
}

crate::submit_tool!(PresentPlan);

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
