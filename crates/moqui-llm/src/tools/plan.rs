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
//! The plan is kept as an artifact of the conversation, of kind `plan`: its text in the first part, and in the second
//! `{summary, steps: [{text, done}], status, file}`. One that was not approved is changed in place when it is presented
//! again. The clients read it in `GET conversation` (`plan`) and from the events `plan.update`.
//!
//! An agent has the tool when it has Plan (`caps::PLAN`), in every mode, so its tool list does not change with the mode.

use moqui_core::entity::{fence, EntityFacade};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Map, Value as Json};

use super::format::ToolError;
use super::schema::{object, Property};
use super::{caps, AgentTool, Classification, ToolInput, ToolOutcome, ToolSpec};
use crate::approval::mode::{self, PlanAllows};
use crate::approval::{self, ApprovalRequest, ApprovalView, ChangeRow, PreviewMode, Requested, Resumed, TargetKind};
use crate::run::context::TurnContext;
use crate::run::{self, held, in_tx, quietly, Hold};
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

/// Where a plan stands (`status` of its data).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// The user has it to decide, or it waits to be presented again after their feedback.
    Presented,
    Approved,
    /// Each of its steps is done.
    Done,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::Presented => "presented",
            Status::Approved => "approved",
            Status::Done => "done",
        }
    }
}

pub struct PresentPlan(ToolSpec);

impl Default for PresentPlan {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            NAME,
            "Plan mode: show the user your plan to approve, which ends planning (title, summary, steps, and text, the \
             plan in Markdown, or file, where you wrote it). After they approve, action done with step marks a step done. \
             Action try runs service tools in order where nothing is kept, and answers what each would change.",
            object(&[
                Property::optional("action", "string", "present (default), done or try"),
                Property::optional("title", "string", ""),
                Property::optional("summary", "string", "What changes, in a few lines"),
                Property::optional("steps", "array", "Each step as one line of text, in order"),
                Property::optional("text", "string", "The whole plan, in Markdown"),
                Property::optional("file", "string", "The plan's file, in place of text"),
                Property::optional("step", "integer", "done: the step's number"),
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
        };
        let steps = self.steps.iter().enumerate();
        std::iter::once(row("Summary".to_string(), &self.summary))
            .chain(steps.map(|(at, step)| row(format!("Step {}", at + 1), step)))
            .collect()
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
    /// The conversation's newest plan.
    fn newest(facade: &EntityFacade, conversation_id: &str) -> Result<Option<Self>, Error> {
        let found = facade
            .find(ARTIFACT)?
            .eq("conversationId", Value::string(conversation_id))
            .eq("artifactKind", Value::string(KIND))
            .order_by("createdDate", true)
            .order_by("artifactId", true)
            .limit(1)
            .disable_authz()
            .list()?;
        let Some(row) = found.values().first() else {
            return Ok(None);
        };
        let artifact_id = text_of(row, "artifactId").unwrap_or_default();
        let part = |seq: i64, field: &str| -> Result<Option<String>, Error> {
            Ok(facade
                .find(ARTIFACT_PART)?
                .eq("artifactId", Value::string(&artifact_id))
                .eq("partSeq", Value::I64(seq))
                .disable_authz()
                .one()?
                .and_then(|row| text_of(&row, field)))
        };
        Ok(Some(Self {
            title: text_of(row, "artifactName").unwrap_or_default(),
            run_id: text_of(row, "runId").unwrap_or_default(),
            version: int_of(row, "versionNum").unwrap_or(1),
            text: part(1, "textValue")?.unwrap_or_default(),
            data: part(2, "dataJson")?
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default(),
            updated: row.get("lastUpdatedDate").and_then(crate::millis_of),
            artifact_id,
        }))
    }

    fn status(&self) -> &str {
        self.data.get("status").and_then(Json::as_str).unwrap_or_default()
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
            self.artifact_id = text_of(&row, "artifactId").unwrap_or_default();
            row
        } else {
            facade
                .find(ARTIFACT)?
                .eq("artifactId", Value::string(&self.artifact_id))
                .for_update(true)
                .disable_authz()
                .one()?
                .ok_or_else(|| Error::new(format!("there is no plan {}", self.artifact_id)))?
        };
        row.set("runId", Value::string(&self.run_id));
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
            part.set("artifactId", Value::string(&self.artifact_id));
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
    match quietly(|| Stored::newest(facade, conversation_id)) {
        Ok(plan) => plan.map_or(Json::Null, |plan| plan.to_json()),
        Err(error) => {
            tracing::error!("the plan of agent conversation {conversation_id} could not be read: {error}");
            Json::Null
        }
    }
}

fn unavailable() -> ToolError {
    ToolError::new(
        "unavailable",
        "The plan could not be kept now, so nothing was shown; try again.",
    )
}

/// Change the conversation's newest plan with `change` (given `None` when there is none, it may make one) while this
/// node holds the run, and tell the clients (`plan.update`).
fn change(
    ctx: &mut TurnContext<'_>,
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
            let mut plan = match change(Stored::newest(&facade, &run.conversation_id)?) {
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
    ctx.events.emit(
        "plan.update",
        json!({"artifactId": plan.artifact_id, "version": plan.version, "title": plan.title,
            "status": plan.status(), "steps": plan.data.get("steps")}),
    );
    Ok(plan)
}

/// The data of a plan as presented, its steps not done.
fn data_of(plan: &Presented, status: Status) -> Map<String, Json> {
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
    ])
}

/// `present`: the plan is kept and its approval asked.
fn present(ctx: &mut TurnContext<'_>, args: &Json) -> Result<ToolOutcome, ToolError> {
    if !mode::planning(ctx) {
        return Err(ToolError::new(
            "not_planning",
            "Plan mode is not on, so there is no plan to approve: do the work, each write asking the user. Only the \
             user can turn Plan on.",
        ));
    }
    let mut plan = Presented::of(args)?;
    if let Some(file) = &plan.file {
        let text = file_text(ctx, file)?;
        plan = Presented::of(&Presented { text, ..plan }.args())?;
    }
    let run_id = ctx.run.map(|run| run.run_id.clone()).unwrap_or_default();
    let stored = change(ctx, |earlier| {
        let open = earlier.filter(|earlier| earlier.status() == Status::Presented.as_str());
        Ok(Stored {
            version: open.as_ref().map_or(1, |open| open.version + 1),
            artifact_id: open.map(|open| open.artifact_id).unwrap_or_default(),
            title: plan.title.clone(),
            run_id: run_id.clone(),
            text: plan.text.clone(),
            data: data_of(&plan, Status::Presented),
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
        Requested::Refused(why) => ToolOutcome::Failed(why),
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
    let kept = Presented::of(&view.args).and_then(|plan| {
        change(ctx, |stored| {
            let mut stored = stored.ok_or_else(unavailable)?;
            stored.title.clone_from(&plan.title);
            stored.text.clone_from(&plan.text);
            stored.data = data_of(&plan, Status::Approved);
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
    let edited = view.snapshot["edited"] == json!(true);
    let mut text = format!(
        "The user approved the plan{}. Go on and do its steps in order; it approves no write by itself, so each still \
         asks. After each step call {NAME} with action done and the step's number.\n{}",
        if edited { ", which they edited" } else { "" },
        plan.numbered()
    );
    // the model wrote the text of its own plan: it needs it again only when someone else may have changed it
    if edited || plan.file.is_some() {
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
    change(ctx, |stored| {
        let mut stored = stored
            .filter(|stored| stored.status() != Status::Presented.as_str())
            .ok_or_else(|| ToolError::new("no_plan", "No plan is approved here, so there is no step to mark."))?;
        let mut steps = stored
            .data
            .get("steps")
            .and_then(Json::as_array)
            .cloned()
            .unwrap_or_default();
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

/// What the model reads when the user sent the plan back.
pub(crate) fn sent_back_text(feedback: Option<&str>) -> String {
    match feedback.map(str::trim).filter(|text| !text.is_empty()) {
        Some(feedback) => format!(
            "The user did not approve the plan yet and Plan is still on. Change the plan as they say, look again where \
             you need to, and present it again: {feedback}"
        ),
        None => {
            "The user did not approve the plan and said nothing more. Ask what they want changed; Plan is still on."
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
            other => Err(ToolError::new(
                "bad_action",
                format!("{other} is not an action: present, done or try."),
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
