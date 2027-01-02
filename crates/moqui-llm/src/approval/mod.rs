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

//! Approvals (plans/archive/LLM-A2A-Assist.md 4.8, D3 and D4): every write an agent makes is an `AgentApproval` the server
//! issues, bound to the user, the agent, the tool and the canonical hash of exactly what runs, single use and
//! expiring, and decided by its user in an interactive session. Five things decide in the user's place, each named by the
//! row's `decisionChannel`: a background agent's policy rule (`policy`), Plan for a plan's own file (`mode`), the leave the
//! user gave for a document in the conversation (`grant`, [`grant`]), and in Auto-approve, which the user turned on for the
//! conversation, its classifier and its rules (`auto`, [`auto`]), which may approve or deny; a room member decides a chat
//! run's card in its requester's place. An approval of any of them runs through
//! the same hash check as the user's.
//!
//! A tool that writes (a held screen save, a service tool, a call to another system) does its precheck (the
//! arguments, the user's permission, the agent's role) and its snapshot, then [`request`]s the approval: the row is
//! written Pending, `approval.requested` is stored and the run pauses ([`Requested::Pause`]). A background agent whose
//! policy rule says `policy` is approved at once ([`Requested::Approved`], `decisionChannel` policy). The user decides
//! through [`decide`] with a [`Decider`] made from the request in progress ([`Decider::from_request`]: a browser
//! session with its token, or the terminal; never a header-authenticated request, an agent's screen session,
//! `agent-apps` or internal code): Approve, Reject with feedback, or Edit in screen, a hand-off to the user's own Save
//! ([`handoff`]). The decision is input for the run, which resumes the paused call: the tool reads it ([`for_call`],
//! [`resumed`]), checks for conflicts, moves the approval to Executing with the hash recomputed from the arguments it is
//! about to run ([`begin`]), runs it and records the result ([`finish`]). Status moves are conditional, so an approval
//! runs at most once; one whose step stopped while it was Executing is UnknownOutcome, never run again and never
//! reported as not run ([`close_for_call`], [`expire_for_run`]). [`preview`] runs a write in the sim overlay on demand, or always for a tool configured so.

pub mod audience;
pub mod auto;
pub mod grant;
pub mod handoff;
pub(crate) mod learn;
pub mod mode;
pub mod preview;
pub mod steps;
pub mod ticket;

#[cfg(test)]
mod auto_tests;
#[cfg(test)]
pub(crate) mod plan_tests;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::visible::{self, Hidden};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use self::auto::judge::Decision as Judged;
use self::mode::Mode;
use crate::prompt::Surface;
use crate::run::context::TurnContext;
use crate::run::{self, in_tx, quietly, EventSink, Hold};
use crate::tools::{ApprovalMode, Classification, Pause, PauseKind};
use crate::{millis_of, text_of};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{fence, EntityFacade, EntityValue};

pub(crate) const APPROVAL: &str = "moqui.agent.AgentApproval";
pub(crate) const HANDOFF: &str = "moqui.agent.AgentHandoff";
const TOOL_CALL: &str = "moqui.agent.AgentToolCall";

/// An approval's status: its `StatusItem` is [`ApprovalStatus::status_id`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Executing,
    Executed,
    Failed,
    Rejected,
    Expired,
    Conflict,
    HandedOff,
    /// It began (Executing) and the step running it stopped before it recorded what the write came to: it may have
    /// taken effect, and it never runs again.
    UnknownOutcome,
    /// It ran (Executed) and was undone afterwards: an application's undo of what it changed, such as a skill
    /// change put back to its earlier version (`revertedDate`).
    Reverted,
}

impl ApprovalStatus {
    pub const ALL: [ApprovalStatus; 11] = [
        ApprovalStatus::Pending,
        ApprovalStatus::Approved,
        ApprovalStatus::Executing,
        ApprovalStatus::Executed,
        ApprovalStatus::Failed,
        ApprovalStatus::Rejected,
        ApprovalStatus::Expired,
        ApprovalStatus::Conflict,
        ApprovalStatus::HandedOff,
        ApprovalStatus::UnknownOutcome,
        ApprovalStatus::Reverted,
    ];

    pub fn status_id(self) -> &'static str {
        match self {
            ApprovalStatus::Pending => "AgaPending",
            ApprovalStatus::Approved => "AgaApproved",
            ApprovalStatus::Executing => "AgaExecuting",
            ApprovalStatus::Executed => "AgaExecuted",
            ApprovalStatus::Failed => "AgaFailed",
            ApprovalStatus::Rejected => "AgaRejected",
            ApprovalStatus::Expired => "AgaExpired",
            ApprovalStatus::Conflict => "AgaConflict",
            ApprovalStatus::HandedOff => "AgaHandedOff",
            ApprovalStatus::UnknownOutcome => "AgaUnknownOutcome",
            ApprovalStatus::Reverted => "AgaReverted",
        }
    }

    /// The `statusCode`, as the events and the cards name it.
    pub fn as_str(self) -> &'static str {
        match self {
            ApprovalStatus::Pending => "pending",
            ApprovalStatus::Approved => "approved",
            ApprovalStatus::Executing => "executing",
            ApprovalStatus::Executed => "executed",
            ApprovalStatus::Failed => "failed",
            ApprovalStatus::Rejected => "rejected",
            ApprovalStatus::Expired => "expired",
            ApprovalStatus::Conflict => "conflict",
            ApprovalStatus::HandedOff => "handed-off",
            ApprovalStatus::UnknownOutcome => "unknown-outcome",
            ApprovalStatus::Reverted => "reverted",
        }
    }

    pub fn from_status_id(status_id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.status_id() == status_id)
    }

    pub fn can_move_to(self, to: ApprovalStatus) -> bool {
        TRANSITIONS.contains(&(self, to))
    }
}

/// Every allowed move, the `StatusFlowTransition` rows of `data/AgentTypeData.xml` (a test compares the two). Approved
/// goes to Failed when the arguments about to run do not hash to the approved ones, and to Expired when its run ends
/// before it runs; Executing goes to UnknownOutcome when the step running it stopped before it recorded the result;
/// Executed goes to Reverted when an application undoes what it ran.
pub const TRANSITIONS: &[(ApprovalStatus, ApprovalStatus)] = &[
    (ApprovalStatus::Pending, ApprovalStatus::Approved),
    (ApprovalStatus::Pending, ApprovalStatus::Rejected),
    (ApprovalStatus::Pending, ApprovalStatus::Expired),
    (ApprovalStatus::Pending, ApprovalStatus::Conflict),
    (ApprovalStatus::Pending, ApprovalStatus::HandedOff),
    (ApprovalStatus::Approved, ApprovalStatus::Executing),
    (ApprovalStatus::Approved, ApprovalStatus::Conflict),
    (ApprovalStatus::Approved, ApprovalStatus::Failed),
    (ApprovalStatus::Approved, ApprovalStatus::Expired),
    (ApprovalStatus::Executing, ApprovalStatus::Executed),
    (ApprovalStatus::Executing, ApprovalStatus::Failed),
    (ApprovalStatus::Executing, ApprovalStatus::UnknownOutcome),
    (ApprovalStatus::HandedOff, ApprovalStatus::Executed),
    (ApprovalStatus::HandedOff, ApprovalStatus::Expired),
    // "Let Assist save it" (plans/archive/LLM-A2A-Assist2.md AS17)
    (ApprovalStatus::HandedOff, ApprovalStatus::Approved),
    (ApprovalStatus::Executed, ApprovalStatus::Reverted),
];

/// What an approval runs (`targetKind`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TargetKind {
    /// A screen transition the gate held: the arguments are a [`crate::screen::PendingWrite`].
    #[default]
    Screen,
    /// A service: the arguments are its parameters.
    Service,
    /// Any other tool call (another system's tool, an add-on tool): the arguments are the call's.
    Tool,
    /// A change set of files (plans/archive/design-dev-aide.md 13.3): the arguments are the files with their base hashes and
    /// texts; the snapshot's `changeSet` is what the card shows. Review hands it to the editor.
    File,
    /// A plan ([`crate::tools::plan`]): the arguments are its title, summary, steps and text. Approving it ends Plan and
    /// runs nothing.
    Plan,
    /// A tool a screen defines ([`crate::tools::screen_tool`]): the arguments are the page it was offered on, its name
    /// and what the call gives it.
    ScreenTool,
    /// The branches of worktrees merged into the trees they are of, which the dev tools' `vcs` asks for: the arguments are the
    /// commits and the trees the merges give, which no one edits; the snapshot's `landing` is what the card shows.
    Landing,
}

impl TargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TargetKind::Screen => "screen",
            TargetKind::Service => "service",
            TargetKind::Tool => "tool",
            TargetKind::File => "file",
            TargetKind::Plan => "plan",
            TargetKind::ScreenTool => "screen-tool",
            TargetKind::Landing => "landing",
        }
    }

    /// Whether the sim can run it ([`ApprovalView::can_preview`] for one approval).
    pub fn in_sim(self) -> bool {
        matches!(self, TargetKind::Screen | TargetKind::Service | TargetKind::ScreenTool)
    }

    /// Whether its card in a chat room, and its line over a mesh, are short of what is approved: a landing has too much
    /// for one, and a screen's tool says what is in a document that the others there may not read. It is approved in
    /// Assist, and may be rejected anywhere.
    pub fn is_shown_in_short(self) -> bool {
        matches!(self, TargetKind::ScreenTool | TargetKind::Landing)
    }

    pub fn parse(text: &str) -> Option<Self> {
        [
            TargetKind::Screen,
            TargetKind::Service,
            TargetKind::Tool,
            TargetKind::File,
            TargetKind::Plan,
            TargetKind::ScreenTool,
            TargetKind::Landing,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == text.trim())
    }
}

/// One row of the card: a field's current value against the proposed one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRow {
    /// The request or parameter name.
    pub field: String,
    pub label: String,
    pub current: String,
    pub proposed: String,
    /// Where a value of a screen's tool comes from when the call does not give it: `default`; `page`; `replaceable`, the
    /// page's unless the screen sets another; `screen`, what the screen sets (no value when that is not known before it
    /// runs); `defaultOrScreen` and `maybeScreen`, a default or none unless a script of the screen sets one; and
    /// `pageOnly`, of the page and no parameter of the tool. Of a value a screen write posts that is no change of a field:
    /// `address`, `password`, `hidden` or `asItWas` ([`crate::screen::PostedOrigin`]). Empty for a change.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin: String,
    /// The card keeps it under "Details": the words of the tool's preview say what it comes to
    /// ([`crate::tools::screen_tool`] decides, never the tool), or the page had it before a screen write.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub folded: bool,
    /// Of a folded one: the words do not say it whole, so the fold says that there is more.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
}

impl ChangeRow {
    /// The rows of a call whose arguments go out as they are: each value whole, as the user decides on all of it, and one
    /// whose name is a secret's named with its value hidden.
    pub(crate) fn of_arguments(args: &Json) -> Vec<Self> {
        let redact_keys = crate::tools::title::redact_keys();
        let named = args.as_object().into_iter().flatten();
        named
            .map(|(name, value)| Self {
                field: name.clone(),
                label: name.clone(),
                proposed: if crate::tools::data::credential_name(name, &redact_keys) {
                    crate::tools::screen_tool::HIDDEN.to_string()
                } else {
                    crate::tools::lazy::plain(value)
                },
                ..Self::default()
            })
            .collect()
    }
}

/// Where an Edit in screen takes the user: the screen and the form the write came from, and the transition whose save
/// the hand-off watches for ([`handoff`]). The values filled are the request's changes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffTarget {
    /// The screen path the form is on, and its parameters.
    pub path: String,
    #[serde(default)]
    pub parameters: BTreeMap<String, String>,
    /// The qvt `domId` of the form.
    #[serde(default)]
    pub form: String,
    /// The transition's screen location and name, as the observer sees them.
    pub screen_location: String,
    pub transition: String,
    /// The transition's extra path (`…/updateOrder/ORD1`): a save of another record is not this one.
    #[serde(default)]
    pub extra_path: Vec<String>,
    /// The request names the outcome reports, the values the user saved.
    #[serde(default)]
    pub fields: Vec<String>,
}

/// Whether the write's effects are run in the sim before the user decides (`AgentToolExposure.previewMode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewMode {
    /// Never: the card has no Preview effects.
    None,
    /// On the card's Preview effects button.
    #[default]
    OnDemand,
    /// Before the card is shown (a destructive or bulk tool).
    Always,
}

impl PreviewMode {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "none" => Some(PreviewMode::None),
            "on-demand" | "" => Some(PreviewMode::OnDemand),
            "always" => Some(PreviewMode::Always),
            _ => None,
        }
    }
}

/// Where an act takes effect: a fact that its tool's code on the server checked, never the model's word. The modes' rules go by
/// it before all else ([`auto::act_of`]): what stays in a worktree is not live.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActPlace {
    /// The main tree, this server, or anything else outside the other places.
    #[default]
    Live,
    /// The session's own worktree and nothing outside it: files that no server loads, or a commit on its own branch that runs
    /// no program of the repository.
    Worktree,
    /// This machine, which runs the code of a changed worktree: nobody judged those changes as they were made.
    WorktreeHost,
}

/// What a tool asks the user to approve, after its precheck.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ApprovalRequest {
    pub target_kind: TargetKind,
    /// The service name, or `<screen location>#<transition>`, or the tool's own target.
    pub target_name: String,
    /// WRITE, DESTRUCTIVE or EXTERNAL; a READ tool's held write is a WRITE.
    pub classification: Classification,
    /// Exactly what runs: the arguments the hash covers and the executor runs.
    pub args: Json,
    /// One line for the card and the model: what it does to what.
    pub summary: String,
    /// The snapshot rows: each changed field, current against proposed.
    pub changes: Vec<ChangeRow>,
    /// The rest of the snapshot the conflict check compares: a record, its key and `lastUpdatedStamp`.
    pub snapshot: Json,
    /// The records it changes, for the card's chips.
    pub record_refs: Json,
    pub preview: PreviewMode,
    /// Edit in screen is offered: where it takes the user.
    pub handoff: Option<HandoffTarget>,
    /// Where it takes effect.
    pub place: ActPlace,
    /// Only a person decides it: no policy approves it (a file's deletion in a live tree).
    pub always_asks: bool,
    /// Why it may be asked for in Plan; `None` is a write, refused there ([`mode`]).
    pub plan_allows: Option<mode::PlanAllows>,
    /// A read of another system, asked for only because its conversation is private ([`crate::private`]): the agent needs no
    /// leave to write for it, and Plan does not refuse it.
    pub outside_read: bool,
    /// Why the user decides it in Auto-approve, where its tool knows more than the arguments say ([`auto::file_asks`]).
    pub asks: Option<String>,
    /// What the server knows of the act, for Auto-approve's classifier ([`auto`]): facts of the tool's own, never a word
    /// the agent wrote of it.
    pub facts: Json,
    /// The one document it changes, for a tool held to it: the user is asked once for it in a conversation ([`grant`]).
    pub document: Option<grant::DocumentAsk>,
    /// What the tool needs again when its call resumes ([`ApprovalView::kept`]); no card shows it.
    pub kept: Json,
    /// The sign-in that approving it asks of the person ([`Decider::confirm`]).
    pub sign_in: SignIn,
}

/// The sign-in that approving an act asks of the person, as doing it themselves would (docs/security/Recent-Auth.md, "An
/// agent's action"). A service or a screen asks where it runs, and there refuses an agent, which has no sign-in, so its
/// approval asks nothing here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SignIn {
    #[default]
    None,
    /// A recent one: a write of the server's conf.
    Recent,
    /// What the command line asks: a recent one as it is opened, and none while it is used.
    Shell,
}

impl SignIn {
    fn as_str(self) -> &'static str {
        match self {
            SignIn::None => "",
            SignIn::Recent => "recent",
            SignIn::Shell => "shell",
        }
    }

    /// Keeps it in the snapshot of an approval, which only the server writes.
    fn keep(self, snapshot: &mut Json) {
        if self != SignIn::None {
            snapshot["signIn"] = json!(self.as_str());
        }
    }

    /// Asks the person who decides in the request in progress.
    fn confirm(self) -> Result<(), DecideError> {
        let shell = moqui_core::service::OpenedTool::Shell;
        if self == SignIn::None || (self == SignIn::Shell && shell.is_open()) {
            return Ok(());
        }
        moqui_core::service::assert_person_confirmed()
            .map_err(|error| DecideError::SignIn(error.message().to_string()))?;
        if self == SignIn::Shell {
            shell.open();
        }
        Ok(())
    }
}

/// What [`request`] came to. A tool gives the model the text of [`Requested::Denied`] as it is.
#[derive(Clone, Debug, PartialEq)]
pub enum Requested {
    /// The run pauses for the user's decision: the tool returns it as [`crate::tools::ToolOutcome::Pause`].
    Pause(Pause),
    /// A background agent's policy approved it, Plan its own file, Auto-approve, or an Allow once of the user's: the tool
    /// runs it now, through [`begin`] with the grant's id.
    Approved(Grant),
    /// Auto-approve denied it: the call fails with this, an error that says why and what to do instead.
    Denied(String),
    /// It cannot be approved here (the agent may not write, nobody can be asked, the row could not be written): the
    /// model reads why, and nothing was changed.
    Refused(String),
}

/// An approval that may run: its id and the hash of what was approved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grant {
    pub approval_id: String,
    pub args_hash: String,
}

/// An approval as stored.
#[derive(Clone, Debug, PartialEq)]
pub struct ApprovalView {
    pub approval_id: String,
    pub run_id: String,
    pub tool_call_id: String,
    pub user_id: String,
    pub agent_id: String,
    pub classification: Classification,
    pub target_kind: TargetKind,
    pub target_name: String,
    pub args: Json,
    pub args_hash: String,
    /// `{summary, changes, record, handoff?, edited?}`.
    pub snapshot: Json,
    pub record_refs: Json,
    pub preview: Option<Json>,
    pub status: ApprovalStatus,
    pub decision_user_id: Option<String>,
    pub decision_channel: Option<String>,
    pub feedback: Option<String>,
    /// Epoch milliseconds.
    pub expires: Option<i64>,
    pub created: Option<i64>,
    pub result: Option<Json>,
    pub policy: Option<String>,
    /// How Auto-approve judged it: `{decision, rule, reason}`.
    pub verdict: Option<Json>,
}

impl ApprovalView {
    pub fn of(row: &EntityValue) -> Self {
        let json_of = |field: &str| text_of(row, field).and_then(|text| serde_json::from_str::<Json>(&text).ok());
        Self {
            approval_id: text_of(row, "agentApprovalId").unwrap_or_default(),
            run_id: text_of(row, "agentRunId").unwrap_or_default(),
            tool_call_id: text_of(row, "toolCallId").unwrap_or_default(),
            user_id: text_of(row, "userId").unwrap_or_default(),
            agent_id: text_of(row, "agentId").unwrap_or_default(),
            classification: text_of(row, "classificationEnumId")
                .and_then(|class| Classification::parse(&class))
                .unwrap_or(Classification::Write),
            target_kind: text_of(row, "targetKind")
                .and_then(|kind| TargetKind::parse(&kind))
                .unwrap_or_default(),
            target_name: text_of(row, "targetName").unwrap_or_default(),
            args: json_of("argumentsJson").unwrap_or(Json::Null),
            args_hash: text_of(row, "argumentsHash").unwrap_or_default(),
            snapshot: json_of("snapshotJson").unwrap_or_else(|| json!({})),
            record_refs: json_of("recordRefsJson").unwrap_or(Json::Null),
            preview: json_of("previewJson"),
            status: text_of(row, "statusId")
                .and_then(|status| ApprovalStatus::from_status_id(&status))
                .unwrap_or(ApprovalStatus::Pending),
            decision_user_id: text_of(row, "decidedByUserId"),
            decision_channel: text_of(row, "decisionChannel"),
            feedback: text_of(row, "reason"),
            expires: row.get("expireDate").and_then(millis_of),
            created: row.get("requestedDate").and_then(millis_of),
            result: json_of("resultJson"),
            policy: text_of(row, "policy"),
            verdict: text_of(row, "verdict").map(|decision| {
                json!({"decision": decision, "rule": text_of(row, "verdictRule"),
                    "reason": text_of(row, "verdictReason")})
            }),
        }
    }

    /// The snapshot rows.
    pub fn changes(&self) -> Vec<ChangeRow> {
        self.snapshot
            .get("changes")
            .and_then(|changes| serde_json::from_value(changes.clone()).ok())
            .unwrap_or_default()
    }

    /// The sign-in its approval asks for. One kept with none, which the user's edits made one that asks, is the tool's to
    /// refuse as it runs.
    pub fn sign_in(&self) -> SignIn {
        [SignIn::Recent, SignIn::Shell]
            .into_iter()
            .find(|one| self.snapshot["signIn"] == one.as_str())
            .unwrap_or_default()
    }

    /// What the tool kept for the call's resume ([`ApprovalRequest::kept`]).
    pub fn kept(&self) -> &Json {
        &self.snapshot["kept"]
    }

    /// What it is in a line, with a mark for what is hidden in that.
    pub fn summary(&self) -> String {
        let summary = self.snapshot["summary"].as_str().unwrap_or_default();
        visible::mark(summary, &mut Hidden::default()).into_owned()
    }

    /// The summary where there is no card: that something is hidden in what is approved comes with it.
    pub fn said(&self) -> String {
        match self.hidden().count() {
            0 => self.summary(),
            count => format!("{} ({})", self.summary(), hidden_said(count)),
        }
    }

    /// What is hidden in what is approved: in its arguments, and in a landing in all that lands.
    fn hidden(&self) -> Hidden {
        let mut hidden = hidden_in(&without_kept_bom(&self.args, &self.snapshot["changeSet"]));
        if hidden.count() == 0 {
            for shown in ["summary", "changes", "record", "screenTool", "document", "changeSet"] {
                hidden.add(&hidden_in(&self.snapshot[shown]));
            }
        }
        hidden
    }

    /// [`hidden_json`] of what is approved, as its card has it.
    pub(crate) fn hidden_json(&self) -> Json {
        match &self.snapshot["landing"]["hidden"] {
            Json::Null => hidden_json(&self.hidden()),
            of_landing => of_landing.clone(),
        }
    }

    /// The changes of a screen write's card, not what the form posts beside them, each with the value that is proposed: the
    /// held write's own, as the card's row keeps a secret's back.
    pub(crate) fn proposed(&self) -> Vec<(ChangeRow, String)> {
        let held = (self.target_kind == TargetKind::Screen)
            .then(|| serde_json::from_value::<crate::screen::PendingWrite>(self.args.clone()).ok())
            .flatten()
            .map(|write| write.changes)
            .unwrap_or_default();
        let given = self.changes().into_iter().filter(|change| change.origin.is_empty());
        let each = given.map(|row| {
            let own = held.iter().find(|change| change.field == row.field);
            let value = own.map_or_else(|| row.proposed.clone(), |change| change.proposed.clone());
            (row, value)
        });
        each.collect()
    }

    /// The values of a hand-off: each as it goes into the form, and as its card shows it (`shown`) where that is not the same.
    pub(crate) fn handoff_values(&self) -> Vec<Json> {
        let each = self.proposed().into_iter().map(|(change, proposed)| {
            let mut value = json!({"field": change.field, "label": change.label, "value": proposed});
            let mut hidden = Hidden::default();
            let shown = visible::mark(&change.proposed, &mut hidden);
            if hidden.count() > 0 || change.proposed != proposed {
                value["shown"] = json!(shown);
            }
            value
        });
        each.collect()
    }

    /// Where an Edit in screen takes the user, when it is offered.
    pub fn handoff_target(&self) -> Option<HandoffTarget> {
        self.snapshot
            .get("handoff")
            .and_then(|target| serde_json::from_value(target.clone()).ok())
    }

    /// A plan's card: the plan as it would be approved, its artifact, and the modes it may be approved with (`next`).
    fn plan(&self) -> Json {
        if self.target_kind != TargetKind::Plan {
            return Json::Null;
        }
        let mut plan = self.args.clone();
        for key in ["artifactId", "next"] {
            plan[key] = self.snapshot["plan"][key].clone();
        }
        plan
    }

    /// Whether the sim can show what it would change: not for a tool that says so itself, nor for one that changes an open
    /// document, which the sim does not hold.
    pub fn can_preview(&self) -> bool {
        self.target_kind.in_sim()
            && self.snapshot["document"].is_null()
            && self.snapshot["screenTool"]["preview"].is_null()
    }

    /// The document of a screen tool's card, and whether approving it lets the agent go on changing it.
    fn document(&self) -> Json {
        let Ok(ask) = serde_json::from_value::<grant::DocumentAsk>(self.snapshot["document"].clone()) else {
            return Json::Null;
        };
        let mut card = ask.card();
        card["once"] = json!(self.snapshot["grants"] != json!(true));
        card
    }

    /// What a card shows: never the hash. What is hidden in a text that is read there has a mark in its place, and `hidden`
    /// says how much there is and what; what an edit begins from (`arguments`, a change set's `values`) is as it is.
    pub fn to_json(&self) -> Json {
        let hidden = self.hidden_json();
        let shown = |value: &Json| marked(value, &mut Hidden::default());
        let mut change_set = shown(&self.snapshot["changeSet"]);
        if let Some(values) = self.snapshot["changeSet"].get("values") {
            change_set["values"] = values.clone();
        }
        json!({
            "hidden": hidden,
            "approvalId": self.approval_id,
            "runId": self.run_id,
            "toolCallId": self.tool_call_id,
            "classification": self.classification.as_str(),
            "targetKind": self.target_kind.as_str(),
            "targetName": self.target_name,
            "summary": self.summary(),
            "changes": shown(&json!(self.changes())),
            "record": shown(&self.snapshot["record"]),
            "recordRefs": self.record_refs,
            "status": self.status.as_str(),
            "decisionChannel": self.decision_channel,
            "feedback": self.feedback,
            // how Auto-approve judged it, for its card and the mark on its step
            "auto": self.verdict,
            "expiresAt": self.expires,
            "canEdit": self.snapshot.get("handoff").is_some_and(|target| !target.is_null()),
            "preview": self.preview.as_ref().map(shown),
            "result": self.result,
            // a change set's card: the artifacts it changes, its files with their counts, and its editable values
            "changeSet": change_set,
            "plan": shown(&self.plan()),
            // a landing's: where it lands, its files with their changes, and the specs that ran on exactly it
            "landing": shown(&self.snapshot["landing"]),
            // a screen's tool: its page, what it says it would change, and the document it asks for
            "screenTool": shown(&crate::tools::screen_tool::card(&self.snapshot["screenTool"])),
            "document": shown(&self.document()),
            // a change set's, and a card whose Approve acts in the page first (`pageAction` in its snapshot: the drawer's
            // moqui.assist.approvalActions, as the dev tools' terminal open), which approves with them
            // a screen's tool: what the call gives it, which the user may edit
            // a plan's, where its text has marks
            "arguments": if self.target_kind == TargetKind::File
                || self.snapshot["pageAction"] == json!(true)
                || (self.target_kind == TargetKind::Plan && !hidden.is_null())
            {
                self.args.clone()
            } else if self.target_kind == TargetKind::ScreenTool {
                self.args["arguments"].clone()
            } else {
                Json::Null
            },
        })
    }
}

/// `value` with a mark in each of its texts for what is hidden there, which is added to `hidden`.
pub(crate) fn marked(value: &Json, hidden: &mut Hidden) -> Json {
    match value {
        Json::String(text) => json!(visible::mark(text, hidden)),
        Json::Array(items) => items.iter().map(|item| marked(item, hidden)).collect(),
        Json::Object(map) => map
            .iter()
            .map(|(key, value)| (visible::mark(key, hidden).into_owned(), marked(value, hidden)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        other => other.clone(),
    }
}

/// The arguments of a change of files with no byte order mark at the beginning of a text whose file has one already: it
/// stays as it is. Its change set's snapshot names those files (`byteOrderMarks`).
pub(crate) fn without_kept_bom<'a>(args: &'a Json, change_set: &Json) -> Cow<'a, Json> {
    let Some(had) = change_set["byteOrderMarks"].as_array().filter(|had| !had.is_empty()) else {
        return Cow::Borrowed(args);
    };
    let mut args = args.clone();
    for file in args["files"].as_array_mut().into_iter().flatten() {
        let text = file["text"]
            .as_str()
            .filter(|_| had.contains(&file["file"]))
            .and_then(|text| text.strip_prefix('\u{feff}'));
        if let Some(text) = text.map(str::to_string) {
            file["text"] = json!(text);
        }
    }
    Cow::Owned(args)
}

pub(crate) fn hidden_in(value: &Json) -> Hidden {
    let mut hidden = Hidden::default();
    marked(value, &mut hidden);
    hidden
}

/// What a card says of `hidden`: how many characters, and which; null for none.
#[must_use]
pub fn hidden_json(hidden: &Hidden) -> Json {
    match hidden.count() {
        0 => Json::Null,
        count => json!({"count": count, "names": hidden.names()}),
    }
}

/// The summary of `card` ([`ApprovalView::to_json`]) after how much is hidden in what is approved, for a line that may be cut.
pub(crate) fn said_first(card: &Json) -> String {
    let summary = card["summary"].as_str().unwrap_or_default();
    match card["hidden"]["count"]
        .as_u64()
        .and_then(|count| usize::try_from(count).ok())
    {
        Some(count) => format!("{}: {summary}", hidden_said(count)),
        None => summary.to_string(),
    }
}

/// `3 hidden characters in this`.
pub(crate) fn hidden_said(count: usize) -> String {
    format!("{} in this", crate::tools::title::counted(count, "hidden character"))
}

/// The state a run pauses in for `kind` on `surface`: over A2A and MCP an approval (or its hand-off) waits for the
/// human owner in Moqui, which is AuthRequired (plan 4.8, J21); every other pause, and every pause elsewhere, is the
/// kind's own state.
pub fn pause_state(kind: PauseKind, surface: Surface) -> run::RunState {
    match kind {
        PauseKind::Approval | PauseKind::Handoff if matches!(surface, Surface::A2a | Surface::Mcp) => {
            run::RunState::AuthRequired
        }
        _ => kind.state(),
    }
}

/// The page where an approval's owner decides it when the surface has no card of its own (A2A, MCP): the drawer opened
/// on the run's conversation, which shows the card, at `base_url`.
pub fn link(base_url: &str, conversation_id: &str) -> String {
    // a conversation id is a sequenced id: nothing in it needs encoding
    format!("{}/qapps?assist={conversation_id}", base_url.trim_end_matches('/'))
}

/// [`link`] on this server to the card of a manager's task in its conversation `conversation_id`: the page opens Assist at
/// exactly that one, where its worker's result, approval or question waits (docs/ai/Assist.md "Workers").
pub fn card_path(conversation_id: &str, task_id: &str) -> String {
    format!("{}&assistTask={task_id}", link("", conversation_id))
}

/// The data part of an approval decided by link (plan 4.8): `{type: "moqui.approval", approvalId, url, expiresAt,
/// summary, status}`, the time as RFC 3339. Never the arguments' hash.
pub fn link_data(view: &ApprovalView, url: &str) -> Json {
    let expires = view
        .expires
        .and_then(|at| jiff::Timestamp::from_millisecond(at).ok())
        .map(|at| at.to_string());
    json!({"type": "moqui.approval", "approvalId": view.approval_id, "url": url, "expiresAt": expires,
        "summary": view.said(), "hidden": hidden_json(&view.hidden()), "status": view.status.as_str()})
}

/// The hash an approval is bound by: SHA-256 over the RFC 8785 canonical JSON of `{v: 1, userId, agentId, toolName,
/// target: {kind, name}, args}`. The executor computes it again from the arguments it is about to run.
pub fn approval_hash(
    user_id: &str,
    agent_id: &str,
    tool_name: &str,
    kind: TargetKind,
    target_name: &str,
    args: &Json,
) -> String {
    moqui_lib::json::canonical_sha256(&json!({
        "v": 1,
        "userId": user_id,
        "agentId": agent_id,
        "toolName": tool_name,
        "target": {"kind": kind.as_str(), "name": target_name},
        "args": args,
    }))
}

/// A new approval id: 128 random bits as hex.
fn new_id() -> Result<String, Error> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|error| Error::new(format!("random source failed: {error}")))?;
    Ok(moqui_lib::codec::hex_encode(&bytes))
}

/// A background agent: its run is a job, and every surface it serves is (plan 4.8: policy approves only for them). A
/// job run whose starter lowered `approval.policy` away (an eval experiment's, whose text may be another user's) is not:
/// its writes need a person, so with nobody to ask they are refused.
pub(crate) fn is_background(ctx: &TurnContext<'_>) -> bool {
    ctx.surface == Surface::Job
        && ctx.caps.has(crate::tools::caps::APPROVAL_POLICY)
        && !ctx.agent.surfaces.is_empty()
        && ctx.agent.surfaces.iter().all(|surface| *surface == Surface::Job)
}

fn factory_and_facade() -> Option<(Arc<ExecutionContextFactory>, EntityFacade)> {
    let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))?;
    let facade = factory.entity()?;
    Some((factory, facade))
}

/// Ask for the approval of a write, after the tool's precheck: refused when the agent's policy does not let it write
/// (its write rule, or a DESTRUCTIVE call without `allowDestructive`), when the call has no run, or when nobody can be
/// asked and no policy decides; approved at once by a policy rule of a background agent; else a Pending row, the
/// `approval.requested` event and a pause. A tool with `previewMode` always (or a DESTRUCTIVE one that has not turned
/// it off) is previewed first when the sim is available. In Plan only what [`mode::PlanAllows`] names is asked for.
///
/// In Auto-approve the act is judged first ([`auto::judge`]): approved it runs at once, denied the call fails, and asked it
/// is the card it would have been, with the reason on it. Whatever the mode, an Allow once of the user's for exactly this
/// call is taken before anything is judged.
pub fn request(ctx: &mut TurnContext<'_>, request: &ApprovalRequest) -> Requested {
    // what takes words of a private conversation to another system is its user's alone to decide
    let private = crate::private::must_ask(ctx, request);
    let request = private.as_ref().unwrap_or(request);
    // the round's calls began in a mode that a stop, or the user, may have ended since
    // a call the user's leave may let through is as good as judged: it never runs by a mode they have ended
    if mode::judging(ctx) || (request.document.is_some() && !mode::planning(ctx)) {
        ctx.approvals.run_mode = mode::now(ctx);
    }
    if let Some(why) = mode::check(ctx, request) {
        return Requested::Refused(why);
    }
    let rule = ctx.approvals.write_rule;
    let class = request.classification;
    let is_plan = request.target_kind == TargetKind::Plan;
    if !is_plan
        && !request.outside_read
        && (!rule.offered || (class == Classification::Destructive && !rule.allow_destructive))
    {
        return Requested::Refused(format!(
            "this agent may not make {} calls with {}, so nothing was changed",
            class.as_str(),
            ctx.call.name
        ));
    }
    let Some(run) = ctx.run else {
        return Requested::Refused(
            "a write needs a run that can wait for the user's approval, so nothing was changed".to_string(),
        );
    };
    let by_mode = mode::approves(ctx, request);
    let by_grant = request
        .document
        .as_ref()
        .filter(|_| !request.always_asks)
        .zip(factory_and_facade())
        .and_then(|(document, (_, facade))| grant::covering(ctx, &facade, document, class));
    let by_policy =
        (ctx.approvals.mode == ApprovalMode::Policy && is_background(ctx)) || ctx.approvals.mcp_policy.is_some();
    let what = if request.summary.is_empty() {
        request.target_name.clone()
    } else {
        request.summary.clone()
    };
    if !by_mode && by_grant.is_none() && !(by_policy && !request.always_asks) && !ctx.approvals.can_ask {
        return Requested::Refused(format!(
            "{what} needs the user's approval, and nobody can give it here, so nothing was changed"
        ));
    }
    let Some((factory, facade)) = factory_and_facade() else {
        return Requested::Refused("approvals are not available here, so nothing was changed".to_string());
    };
    let approval_id = match new_id() {
        Ok(id) => id,
        Err(error) => {
            tracing::error!("no approval id for agent run {}: {error}", run.run_id);
            return Requested::Refused("the approval could not be asked now, so nothing was changed".to_string());
        }
    };
    let now = run::now_millis();
    let ttl_minutes = if is_plan {
        crate::facade(&factory).conf().limits.plan_ttl_minutes
    } else {
        ctx.approvals.ttl_minutes
    };
    let expires = now + i64::from(ttl_minutes.max(1)) * 60_000;
    let hash = approval_hash(
        &ctx.user.user_id,
        &ctx.agent.agent_id,
        &ctx.call.name,
        request.target_kind,
        &request.target_name,
        &request.args,
    );
    if mode::auto_enabled() {
        match auto::denied::claim(ctx, &facade, &hash) {
            Ok(Some(grant)) => return allowed_once(ctx, request, grant),
            Ok(None) => {}
            Err(error) => tracing::error!("an Allow once for agent run {} could not be read: {error}", run.run_id),
        }
    }
    let mut judged = None;
    if mode::judging(ctx) && !by_policy && by_grant.is_none() {
        let Some(verdict) = auto::judge::judge(ctx, &factory, &facade, request) else {
            return Requested::Refused("the run was stopped, so nothing was changed".to_string());
        };
        // the user may have ended the mode while the model read
        let verdict = match mode::now(ctx) {
            Mode::Auto => verdict,
            other => {
                ctx.approvals.run_mode = other;
                if let Some(why) = mode::check(ctx, request) {
                    return Requested::Refused(why);
                }
                verdict.late()
            }
        };
        if verdict.decision == Judged::Deny {
            return deny(ctx, request, &factory, &facade, &hash, &what, &verdict);
        }
        judged = Some(verdict);
    }
    let by_auto = judged
        .as_ref()
        .is_some_and(|verdict| verdict.decision == Judged::Approve);
    ctx.approvals.by_auto = by_auto;
    let policy = by_mode || by_auto || by_grant.is_some() || (by_policy && !request.always_asks);
    // a change set's snapshot is what its card shows: the artifacts, the files and their counts
    let mut snapshot = if request.target_kind == TargetKind::File {
        json!({"summary": what, "changes": request.changes, "changeSet": request.snapshot})
    } else if is_plan {
        json!({"summary": what, "changes": request.changes, "plan": request.snapshot})
    } else if request.target_kind == TargetKind::ScreenTool {
        json!({"summary": what, "changes": request.changes, "screenTool": request.snapshot})
    } else if request.target_kind == TargetKind::Landing {
        json!({"summary": what, "changes": request.changes, "landing": request.snapshot})
    } else {
        // `pageAction` is the card's, not the record's: its Approve acts in the page first, with the arguments
        let mut record = request.snapshot.clone();
        let page_action = record.as_object_mut().and_then(|record| record.remove("pageAction"));
        let record = if record.as_object().is_some_and(serde_json::Map::is_empty) {
            Json::Null
        } else {
            record
        };
        let mut snapshot = json!({"summary": what, "changes": request.changes, "record": record});
        if page_action == Some(json!(true)) {
            snapshot["pageAction"] = json!(true);
        }
        snapshot
    };
    if !request.kept.is_null() {
        snapshot["kept"] = request.kept.clone();
    }
    request.sign_in.keep(&mut snapshot);
    if let Some(target) = &request.handoff {
        snapshot["handoff"] = serde_json::to_value(target).unwrap_or(Json::Null);
    }
    if let Some(document) = &request.document {
        snapshot["document"] = serde_json::to_value(document).unwrap_or(Json::Null);
        // approving it lets the agent go on
        snapshot["grants"] = json!(!document.audience.unknown && grant::may_give(ctx, &facade, class));
    }
    let auto_preview = match request.preview {
        PreviewMode::Always => true,
        PreviewMode::OnDemand => class == Classification::Destructive,
        PreviewMode::None => false,
    };
    let in_sim = request.document.is_none() && request.snapshot["preview"].is_null();
    let previewed = (!policy && auto_preview && in_sim && preview::available(&facade)).then(|| {
        preview::run_target(
            &factory,
            &preview::PreviewTarget {
                username: &ctx.user.username,
                agent_id: &ctx.agent.agent_id,
                run_id: Some(&run.run_id),
                approval_id: &approval_id,
                kind: request.target_kind,
                name: &request.target_name,
                args: &request.args,
            },
        )
    });
    let channel = match (by_mode, &by_grant, by_auto) {
        (true, _, _) => Channel::Mode,
        (_, Some(_), _) => Channel::Grant,
        (_, _, true) => Channel::Auto,
        _ => Channel::Policy,
    };
    let policy_name = policy.then(|| match (&ctx.approvals.mcp_policy, rule.sequence) {
        _ if by_mode => Mode::Plan.as_str().to_string(),
        _ if by_grant.is_some() => format!("AgentDocumentGrant {}", by_grant.as_deref().unwrap_or_default()),
        _ if by_auto => auto::judge::FEATURE.to_string(),
        (Some(exposure), _) => exposure.clone(),
        (None, Some(sequence)) => format!("AgentToolPolicy {}#{sequence}", ctx.agent.agent_id),
        (None, None) => format!("AgentToolPolicy {}", ctx.agent.agent_id),
    });
    let holder = ctx.events.holder().clone();
    let tool_call_id = ctx.call.tool_call_id.clone();
    let stored = {
        // run bookkeeping the runtime writes, under the run's lease, so a read tool's fence lifts for it
        let _lifted = fence::lift();
        quietly(|| {
            in_tx(&facade, || {
                run::held(&facade, &run.run_id, &holder, Hold::Lease)?;
                let mut row = facade.make_value(APPROVAL)?;
                row.set("agentApprovalId", Value::string(&approval_id));
                row.set("agentRunId", Value::string(&run.run_id));
                row.set("toolCallId", Value::string(&tool_call_id));
                row.set("userId", Value::string(&ctx.user.user_id));
                row.set("agentId", Value::string(&ctx.agent.agent_id));
                row.set("classificationEnumId", Value::string(class.enum_id()));
                row.set("targetKind", Value::string(request.target_kind.as_str()));
                row.set("targetName", Value::string(&request.target_name));
                row.set("argumentsJson", Value::string(request.args.to_string()));
                row.set("argumentsHash", Value::string(&hash));
                row.set("snapshotJson", Value::string(snapshot.to_string()));
                if !request.record_refs.is_null() {
                    row.set("recordRefsJson", Value::string(request.record_refs.to_string()));
                }
                if let Some(preview) = &previewed {
                    row.set("previewJson", Value::string(preview.to_string()));
                }
                row.set("requestedDate", run::stamp(now));
                row.set("expireDate", run::stamp(expires));
                if let Some(verdict) = &judged {
                    verdict.set_on(&mut row);
                }
                match &policy_name {
                    Some(name) => {
                        row.set("statusId", Value::string(ApprovalStatus::Approved.status_id()));
                        // no person decided what Auto-approve let through
                        if !by_auto {
                            row.set("decidedByUserId", Value::string(&ctx.user.user_id));
                        }
                        row.set("decisionDate", run::stamp(now));
                        row.set("decisionChannel", Value::string(channel.as_str()));
                        row.set("policy", Value::string(name));
                    }
                    None => row.set("statusId", Value::string(ApprovalStatus::Pending.status_id())),
                }
                row.create(&facade)?;
                facade
                    .find(TOOL_CALL)?
                    .eq("toolCallId", Value::string(&tool_call_id))
                    .for_update(true)
                    .disable_authz()
                    .update_all([("agentApprovalId".to_string(), Value::string(&approval_id))])?;
                Ok(ApprovalView::of(&row))
            })
        })
    };
    let view = match stored {
        Ok(view) => view,
        Err(error) => {
            tracing::error!("the approval of agent run {} could not be stored: {error}", run.run_id);
            return Requested::Refused("the approval could not be asked now, so nothing was changed".to_string());
        }
    };
    if let Some(name) = policy_name {
        ctx.events.emit(
            "approval.decided",
            json!({"approvalId": approval_id, "toolCallId": tool_call_id, "decision": "approve",
                "status": ApprovalStatus::Approved.as_str(), "channel": channel.as_str(), "policy": name,
                "auto": view.verdict, "targetKind": request.target_kind.as_str(), "targetName": request.target_name}),
        );
        return Requested::Approved(Grant {
            approval_id,
            args_hash: hash,
        });
    }
    let mut card = view.to_json();
    card["tool"] = json!(ctx.call.name);
    // the risk a loaded skill says the write has: shown on the card, it never skips the approval
    // a screen write by its location and by the URL path of its screen, which skills name (SEC-BOS-133)
    let screen_path = matches!(request.target_kind, TargetKind::Screen)
        .then(|| request.snapshot["path"].as_str())
        .flatten()
        .map(|path| path.split(['?', '#']).next().unwrap_or(path));
    let targets: Vec<&str> = std::iter::once(request.target_name.as_str())
        .chain(screen_path)
        .collect();
    if let Some((skill, risk)) = crate::skills::risk_of_write(ctx, &targets) {
        card["risk"] = json!({"skill": skill, "risk": risk.as_str()});
    }
    // a tool call's write (another system's, a canvas Mutation) has no sim preview
    // a change set previews on the canvas, not in the sim
    // a plan has its services tried while it is made
    card["canPreview"] = json!(view.can_preview() && preview::available(&facade));
    ctx.events
        .signal(json!({"runId": run.run_id, "conversationId": run.conversation_id,
        "approvalId": approval_id, "event": "approval.requested", "summary": view.said()}));
    Requested::Pause(Pause {
        kind: PauseKind::Approval,
        reference: approval_id,
        expires: Some(expires),
        event: Some(("approval.requested".to_string(), card)),
    })
}

/// Whether the user's leave for `document` in the conversation lets the call of `ctx` change it now ([`grant`]), in the mode
/// it works in.
pub(crate) fn granted(ctx: &TurnContext<'_>, document: &grant::DocumentAsk, class: Classification) -> bool {
    !mode::planning(ctx)
        && mode::now(ctx) != Mode::Plan
        && factory_and_facade().is_some_and(|(_, facade)| grant::covering(ctx, &facade, document, class).is_some())
}

/// An approved call that its user took back: Executed goes to Reverted. Answers it as it is now.
pub(crate) fn reverted(facade: &EntityFacade, view: &ApprovalView) -> Result<ApprovalView, Error> {
    quietly(|| {
        in_tx(facade, || {
            move_status(
                facade,
                &view.approval_id,
                &[ApprovalStatus::Executed],
                ApprovalStatus::Reverted,
                Vec::new(),
            )
        })
    })?;
    Ok(ApprovalView {
        status: ApprovalStatus::Reverted,
        ..view.clone()
    })
}

/// The call runs by an Allow once of the user's ([`auto::denied`]).
fn allowed_once(ctx: &mut TurnContext<'_>, request: &ApprovalRequest, grant: Grant) -> Requested {
    let call = ctx.call.tool_call_id.clone();
    ctx.events.emit(
        "approval.decided",
        json!({"approvalId": grant.approval_id, "toolCallId": call, "decision": "approve", "once": true,
            "status": ApprovalStatus::Approved.as_str(), "targetKind": request.target_kind.as_str(),
            "targetName": request.target_name}),
    );
    Requested::Approved(grant)
}

/// Auto-approve denied the act: its row is kept, Rejected, and the call fails with the reason. When it was the last denial
/// the conversation may have, the conversation is back in Manual, which the event `auto.stopped` says.
fn deny(
    ctx: &mut TurnContext<'_>,
    request: &ApprovalRequest,
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    hash: &str,
    what: &str,
    verdict: &auto::judge::Verdict,
) -> Requested {
    let refused = || Requested::Refused("the act could not be judged now, so nothing was changed".to_string());
    let (Some(run), Ok(approval_id)) = (ctx.run, new_id()) else {
        return refused();
    };
    let mut snapshot = json!({"summary": what, "changes": request.changes});
    request.sign_in.keep(&mut snapshot);
    if request.target_kind == TargetKind::ScreenTool {
        // what the call is checked against as it runs, should the user allow it once
        snapshot["screenTool"] = request.snapshot.clone();
        snapshot["document"] = serde_json::to_value(&request.document).unwrap_or(Json::Null);
    }
    let limits = crate::facade(factory).conf().auto_approve.clone();
    let holder = ctx.events.holder().clone();
    let tool_call_id = ctx.call.tool_call_id.clone();
    let now = run::now_millis();
    let stored = {
        let _lifted = fence::lift();
        quietly(|| {
            in_tx(facade, || {
                run::held(facade, &run.run_id, &holder, Hold::Lease)?;
                let mut row = facade.make_value(APPROVAL)?;
                for (field, value) in [
                    ("agentApprovalId", approval_id.as_str()),
                    ("agentRunId", &run.run_id),
                    ("toolCallId", &tool_call_id),
                    ("userId", &ctx.user.user_id),
                    ("agentId", &ctx.agent.agent_id),
                    ("classificationEnumId", request.classification.enum_id()),
                    ("targetKind", request.target_kind.as_str()),
                    ("targetName", &request.target_name),
                    ("argumentsJson", &request.args.to_string()),
                    ("argumentsHash", hash),
                    ("snapshotJson", &snapshot.to_string()),
                    ("statusId", ApprovalStatus::Rejected.status_id()),
                    ("decisionChannel", Channel::Auto.as_str()),
                ] {
                    row.set(field, Value::string(value));
                }
                row.set("requestedDate", run::stamp(now));
                row.set("decisionDate", run::stamp(now));
                verdict.set_on(&mut row);
                row.create(facade)?;
                facade
                    .find(TOOL_CALL)?
                    .eq("toolCallId", Value::string(&tool_call_id))
                    .for_update(true)
                    .disable_authz()
                    .update_all([("agentApprovalId".to_string(), Value::string(&approval_id))])?;
                let stop = auto::denied::after_denial(
                    facade,
                    &run.conversation_id,
                    limits.max_denials_in_row,
                    limits.max_denials,
                )?;
                if let Some(stop) = &stop {
                    row.set(
                        "resultJson",
                        Value::string(json!({auto::denied::STOPPED: stop.denials}).to_string()),
                    );
                    row.update(facade)?;
                }
                Ok((ApprovalView::of(&row), stop))
            })
        })
    };
    let (view, stop) = match stored {
        Ok(stored) => stored,
        Err(error) => {
            tracing::error!("a denial of agent run {} could not be stored: {error}", run.run_id);
            return refused();
        }
    };
    ctx.events.emit(
        "approval.decided",
        json!({"approvalId": approval_id, "toolCallId": tool_call_id, "decision": Judged::Deny.as_str(),
            "status": ApprovalStatus::Rejected.as_str(), "channel": Channel::Auto.as_str(), "auto": view.verdict,
            "targetKind": request.target_kind.as_str(), "targetName": request.target_name}),
    );
    let stopped = stop.is_some();
    if let Some(stop) = stop {
        ctx.approvals.run_mode = Mode::Manual;
        let manual = Mode::Manual.as_str();
        ctx.events.emit(
            "auto.stopped",
            json!({"conversationId": run.conversation_id, "mode": manual, "denials": stop.denials, "inRow": stop.in_row}),
        );
        ctx.events
            .signal(json!({"conversationId": run.conversation_id, "event": "mode.chosen", "mode": manual}));
        if stop.counted != run.conversation_id {
            // a worker's denial ended its manager's mode: the manager's tabs show that
            ctx.events
                .signal(json!({"conversationId": stop.counted, "event": "mode.chosen", "mode": manual}));
        }
    }
    let after = if stopped {
        " That was one denial too many, so Auto-approve is off again: each write asks the user from here on."
    } else {
        ""
    };
    Requested::Denied(
        crate::tools::format::ToolError::new(
            "auto_denied",
            format!(
                "Auto-approve denied this call, so nothing was changed: {} Find a safer way to do what the user asked, or \
                 ask them. Do not work around it: not with another tool or name, nor in smaller steps. The user may allow \
                 exactly this call once (denial {}); until they say so, do not make it again.{after}",
                verdict.reason,
                denial_name(&approval_id),
            ),
        )
        .to_text(),
    )
}

/// What a denial is called in its error and in the message of an Allow once: the start of its id.
pub(crate) fn denial_name(approval_id: &str) -> &str {
    approval_id.get(..8).unwrap_or(approval_id)
}

/// The approval `approval_id`, if there is one.
///
/// # Errors
///
/// Returns an error when the row cannot be read.
pub fn load(facade: &EntityFacade, approval_id: &str) -> Result<Option<ApprovalView>, Error> {
    Ok(facade
        .find(APPROVAL)?
        .eq("agentApprovalId", Value::string(approval_id))
        .disable_authz()
        .one()?
        .map(|row| ApprovalView::of(&row)))
}

/// The approval `approval_id` when it is `user_id`'s; another user's is `None`, as for none (owner-scoped lookups).
///
/// # Errors
///
/// Returns an error when the row cannot be read.
pub fn load_for_owner(facade: &EntityFacade, approval_id: &str, user_id: &str) -> Result<Option<ApprovalView>, Error> {
    Ok(load(facade, approval_id)?.filter(|view| !user_id.is_empty() && view.user_id == user_id))
}

/// Whether the run being made has an executed approval of `target_name`: a grant that covers the rest of the run, as
/// the dev tools' `terminal` tool's first read of a session covers its later ones (plans/archive/Terminal-Fancy2.md D4). False
/// with no run, and when the rows cannot be read.
#[must_use]
pub fn executed_in_run(ctx: &TurnContext<'_>, target_name: &str) -> bool {
    executed_with(ctx, target_name, &[])
}

/// [`executed_in_run`], of an approval the user gave: Auto-approve's own covers nothing once the conversation is in
/// another mode.
#[must_use]
pub fn executed_by_user_in_run(ctx: &TurnContext<'_>, target_name: &str) -> bool {
    executed_with(ctx, target_name, &[Channel::Auto])
}

fn executed_with(ctx: &TurnContext<'_>, target_name: &str, but: &[Channel]) -> bool {
    let Some(run) = ctx.run else {
        return false;
    };
    let Some((_, facade)) = factory_and_facade() else {
        return false;
    };
    quietly(|| -> Result<bool, Error> {
        Ok(facade
            .find(APPROVAL)?
            .eq("agentRunId", Value::string(&run.run_id))
            .eq("targetName", Value::string(target_name))
            .eq("statusId", Value::string(ApprovalStatus::Executed.status_id()))
            .disable_authz()
            .list()?
            .values()
            .iter()
            .any(|row| {
                let channel = text_of(row, "decisionChannel");
                !but.iter().any(|but| channel.as_deref() == Some(but.as_str()))
            }))
    })
    .unwrap_or(false)
}

/// Whether a person decided `approval_id`: not the mode, a policy, a leave given for a document or Auto-approve in their
/// place. An approval that cannot be read was no person's.
#[must_use]
pub fn decided_by_person(approval_id: &str) -> bool {
    let Some((_, facade)) = factory_and_facade() else {
        return false;
    };
    let view = quietly(|| load(&facade, approval_id)).ok().flatten();
    let channel = view.and_then(|view| view.decision_channel);
    channel
        .and_then(|channel| Channel::parse(&channel))
        .is_some_and(|channel| {
            !matches!(
                channel,
                Channel::Policy | Channel::Mode | Channel::Grant | Channel::Auto
            )
        })
}

/// The files that this conversation's change sets wrote with nobody judging them, as Auto-approve lets what stays in its
/// worktree through ([`ActPlace::Worktree`]): each once, as its tool named it. None with no run.
///
/// # Errors
///
/// When the rows cannot be read.
pub fn unjudged_files(ctx: &TurnContext<'_>) -> Result<Vec<String>, Error> {
    let Some(run) = ctx.run else {
        return Ok(Vec::new());
    };
    let (_, facade) = factory_and_facade().ok_or_else(|| Error::new("the database is not there"))?;
    let read = || -> Result<Vec<String>, Error> {
        let runs = facade
            .find(run::RUN)?
            .eq("conversationId", Value::string(&run.conversation_id))
            .disable_authz()
            .list()?;
        let runs = runs.values().iter().filter_map(|row| text_of(row, "agentRunId"));
        let rows = facade
            .find(APPROVAL)?
            .condition(Condition::is_in("agentRunId", runs.map(Value::string).collect()))
            .condition(Condition::is_null("verdictModelId"))
            .eq("targetKind", Value::string(TargetKind::File.as_str()))
            .eq("decisionChannel", Value::string(Channel::Auto.as_str()))
            .disable_authz()
            .list()?;
        let mut files: Vec<String> = rows
            .values()
            .iter()
            .filter_map(|row| serde_json::from_str::<Json>(&text_of(row, "resultJson")?).ok())
            .flat_map(|result| result["written"].as_array().cloned().unwrap_or_default())
            .filter_map(|written| written["file"].as_str().map(str::to_string))
            .collect();
        files.sort();
        files.dedup();
        Ok(files)
    };
    let _lifted = fence::lift();
    quietly(read)
}

/// The sign-in that the card of `approval_id` asked for: for a tool whose arguments the user may edit, which carries out no
/// act that asks for one where its card did not. None when it cannot be read.
#[must_use]
pub fn sign_in_of(approval_id: &str) -> SignIn {
    factory_and_facade()
        .and_then(|(_, facade)| quietly(|| load(&facade, approval_id)).ok().flatten())
        .map_or(SignIn::None, |view| view.sign_in())
}

/// The arguments of the run's executed approvals of `target_name`, oldest first: what each grant was for, when the
/// target alone does not say (the dev tools' `terminal` open, whose session is made when the user approves it). Empty
/// with no run, and when the rows cannot be read.
#[must_use]
pub fn executed_args_in_run(ctx: &TurnContext<'_>, target_name: &str) -> Vec<Json> {
    let Some(run) = ctx.run else {
        return Vec::new();
    };
    let Some((_, facade)) = factory_and_facade() else {
        return Vec::new();
    };
    quietly(|| -> Result<Vec<Json>, Error> {
        Ok(facade
            .find(APPROVAL)?
            .eq("agentRunId", Value::string(&run.run_id))
            .eq("targetName", Value::string(target_name))
            .eq("statusId", Value::string(ApprovalStatus::Executed.status_id()))
            .order_by("agentApprovalId", false)
            .disable_authz()
            .list()?
            .values()
            .iter()
            .filter_map(|row| text_of(row, "argumentsJson").and_then(|text| serde_json::from_str(&text).ok()))
            .collect())
    })
    .unwrap_or_default()
}

/// The newest approval of the call being made (its resume reads it).
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn for_call(ctx: &TurnContext<'_>) -> Result<Option<ApprovalView>, Error> {
    let Some(run) = ctx.run else {
        return Ok(None);
    };
    let Some((_, facade)) = factory_and_facade() else {
        return Ok(None);
    };
    quietly(|| {
        Ok(facade
            .find(APPROVAL)?
            .eq("agentRunId", Value::string(&run.run_id))
            .eq("toolCallId", Value::string(&ctx.call.tool_call_id))
            .order_by("requestedDate", true)
            .limit(1)
            .disable_authz()
            .list()?
            .values()
            .first()
            .map(ApprovalView::of))
    })
}

/// What a paused call resumes with, from its approval.
#[derive(Clone, Debug, PartialEq)]
pub enum Resumed {
    /// The user approved it (or a policy did): check for conflicts, then [`begin`] and run it.
    Approved,
    /// It will not run (rejected, expired, a conflict, already done): what the model reads.
    Done(String),
    /// The user saved it themselves in the screen (Edit in screen), or left it: what the model reads.
    HandedOff(String),
    /// Nothing is decided yet: the call pauses again.
    Waiting(Pause),
}

/// What the call of `view` resumes with: its status, and its hand-off when the user took it to the screen.
///
/// # Errors
///
/// Returns an error when the hand-off cannot be read.
pub fn resumed(view: &ApprovalView) -> Result<Resumed, Error> {
    if let Some((_, facade)) = factory_and_facade() {
        // a watch the user returned to Assist leaves it to the approval's own status (Approved, then run once)
        if let Some(found) = handoff::of_approval(&facade, &view.approval_id)?
            .filter(|found| found.status != handoff::HandoffStatus::Returned)
        {
            return Ok(found.resumed(view));
        }
    }
    Ok(match view.status {
        ApprovalStatus::Approved => Resumed::Approved,
        ApprovalStatus::Pending => Resumed::Waiting(Pause {
            kind: PauseKind::Approval,
            reference: view.approval_id.clone(),
            expires: view.expires,
            event: None,
        }),
        // a room member's rejection is no instruction of the requester's (answered question 12)
        ApprovalStatus::Rejected => match view
            .decision_user_id
            .as_deref()
            .filter(|decider| *decider != view.user_id)
        {
            Some(member) => Resumed::Done(rejected_by_member_text(member)),
            None => Resumed::Done(rejected_text(view.feedback.as_deref())),
        },
        ApprovalStatus::Expired if view.target_kind == TargetKind::Plan => {
            Resumed::Done(crate::tools::plan::EXPIRED.to_string())
        }
        ApprovalStatus::Expired => {
            Resumed::Done("The approval expired before the user decided, so nothing was saved.".to_string())
        }
        ApprovalStatus::Conflict => Resumed::Done(
            "The record changed after this write was proposed, so nothing was saved; read it again and propose the \
             write anew."
                .to_string(),
        ),
        ApprovalStatus::Executing
        | ApprovalStatus::Executed
        | ApprovalStatus::Failed
        | ApprovalStatus::HandedOff
        | ApprovalStatus::UnknownOutcome
        | ApprovalStatus::Reverted => Resumed::Done(format!(
            "This approval is {} already, so it was not run again.",
            view.status.as_str()
        )),
    })
}

/// What the model reads of a rejection: the feedback is its only task now (plan 7.2).
pub fn rejected_text(feedback: Option<&str>) -> String {
    match feedback.map(str::trim).filter(|text| !text.is_empty()) {
        Some(feedback) => format!(
            "The user rejected this write, so nothing was saved. Their feedback is now your only task: {feedback}"
        ),
        None => "The user rejected this write and said nothing more, so nothing was saved. Ask what they want instead."
            .to_string(),
    }
}

/// What the model reads of a rejection by a chat room member who is not the requester: nothing they said, and no task.
pub fn rejected_by_member_text(member: &str) -> String {
    format!(
        "Another member of the chat room ({}) rejected this write, so nothing was saved. This is not an instruction \
         of the person who asked you: ask them what they want instead.",
        crate::prompt::one_line(member, 60)
    )
}

/// Move the approval from one of `from` to `to` with `fields`, in the transaction in place: `None` when it is in
/// none of them (another decision came first), else the row as it was before.
fn move_status(
    facade: &EntityFacade,
    approval_id: &str,
    from: &[ApprovalStatus],
    to: ApprovalStatus,
    fields: Vec<(&str, Value)>,
) -> Result<Option<ApprovalView>, Error> {
    let Some(mut row) = facade
        .find(APPROVAL)?
        .eq("agentApprovalId", Value::string(approval_id))
        .for_update(true)
        .disable_authz()
        .one()?
    else {
        return Ok(None);
    };
    let before = ApprovalView::of(&row);
    if !from.contains(&before.status) {
        return Ok(None);
    }
    if !before.status.can_move_to(to) {
        return Err(Error::new(format!(
            "an approval cannot go from {} to {}",
            before.status.as_str(),
            to.as_str()
        )));
    }
    row.set("statusId", Value::string(to.status_id()));
    for (field, value) in fields {
        row.set(field, value);
    }
    row.update(facade)?;
    Ok(Some(before))
}

/// Start running an approved write: the hash is computed again from the arguments about to run (`args`) with the
/// user, agent and tool of this call, and only a match moves the approval from Approved to Executing, once. A mismatch
/// fails the approval; the caller runs nothing and asks again.
///
/// # Errors
///
/// What the model reads: the approval is not Approved (decided otherwise, run already), or the arguments differ.
pub fn begin(ctx: &mut TurnContext<'_>, approval_id: &str, args: &Json) -> Result<Grant, String> {
    let Some((_, facade)) = factory_and_facade() else {
        return Err("approvals are not available here, so nothing was run".to_string());
    };
    let Some(view) = quietly(|| load(&facade, approval_id)).ok().flatten() else {
        return Err("there is no such approval, so nothing was run".to_string());
    };
    let hash = approval_hash(
        &ctx.user.user_id,
        &ctx.agent.agent_id,
        &ctx.call.name,
        view.target_kind,
        &view.target_name,
        args,
    );
    let matches = view.user_id == ctx.user.user_id
        && view.tool_call_id == ctx.call.tool_call_id
        && constant_time_eq(hash.as_bytes(), view.args_hash.as_bytes());
    // the user turned the tool off for agents since the call paused: the approval fails and nothing runs
    let off = ctx.approvals.turned_off;
    let (to, fields) = if off {
        (
            ApprovalStatus::Failed,
            vec![("resultJson", Value::string(json!({"error": "tool_off"}).to_string()))],
        )
    } else if matches {
        (ApprovalStatus::Executing, Vec::new())
    } else {
        tracing::warn!(
            "the arguments of approval {approval_id} do not hash to the approved ones, so it fails and nothing runs"
        );
        (
            ApprovalStatus::Failed,
            vec![(
                "resultJson",
                Value::string(json!({"error": "arguments_mismatch"}).to_string()),
            )],
        )
    };
    let holder = ctx.events.holder().clone();
    let run_id = ctx.run.map(|run| run.run_id.clone());
    let moved = {
        let _lifted = fence::lift();
        quietly(|| {
            in_tx(&facade, || {
                if let Some(run_id) = &run_id {
                    run::held(&facade, run_id, &holder, Hold::Lease)?;
                }
                move_status(&facade, approval_id, &[ApprovalStatus::Approved], to, fields)
            })
        })
    };
    match moved {
        Ok(Some(_)) if off => Err(crate::tools::format::ToolError::new(
            "tool_off",
            "The user turned this tool off for agents in Assist settings, so nothing ran. Do not work around it; tell \
             the user, who can turn it back on there.",
        )
        .to_text()),
        Ok(Some(_)) if matches => Ok(Grant {
            approval_id: approval_id.to_string(),
            args_hash: hash,
        }),
        Ok(Some(_)) => Err(
            "These are not the arguments the user approved, so nothing was run; propose the write again for a new \
             approval."
                .to_string(),
        ),
        Ok(None) => Err(format!(
            "This approval is {}, not approved, so nothing was run.",
            view.status.as_str()
        )),
        Err(error) => {
            tracing::error!("approval {approval_id} could not start: {error}");
            Err("the approval could not be used now, so nothing was run".to_string())
        }
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len() && left.iter().zip(right).fold(0_u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

/// Record what an approved write came to: Executed or Failed, with its result.
pub fn finish(ctx: &mut TurnContext<'_>, approval_id: &str, ok: bool, result: &Json) {
    let to = if ok {
        ApprovalStatus::Executed
    } else {
        ApprovalStatus::Failed
    };
    settle(ctx, approval_id, &[ApprovalStatus::Executing], to, result);
    if ok {
        learn_from_success(ctx, approval_id);
    }
}

/// After a write succeeded: a lesson when an earlier write of the run failed on the same anchor ([`learn`]), under the
/// requester's memory gate; a failure is logged and the write stands.
fn learn_from_success(ctx: &TurnContext<'_>, approval_id: &str) {
    let (Some(run), Some((factory, facade))) = (ctx.run, factory_and_facade()) else {
        return;
    };
    let _lifted = fence::lift();
    let found = quietly(|| -> Result<_, Error> {
        let Some(done) = load(&facade, approval_id)? else {
            return Ok(None);
        };
        Ok(learn::after_success(&facade, &done)?.map(|lesson| (done.user_id.clone(), lesson)))
    });
    match found {
        Ok(Some((user_id, (anchor, lesson, trigger)))) => {
            if !lesson_gate_open(&factory, &facade, &user_id, &run.conversation_id) {
                return;
            }
            if let Err(error) = crate::memory::propose_lesson(
                &facade,
                &user_id,
                &anchor,
                &lesson,
                Some(&trigger),
                Some(&run.conversation_id),
            ) {
                tracing::warn!("the write of approval {approval_id} was not kept as a lesson: {error}");
            }
        }
        Ok(None) => {}
        Err(error) => tracing::warn!("the earlier writes of approval {approval_id}'s run could not be read: {error}"),
    }
}

/// Whether `user_id` keeps lessons now: their memory gate (their preference, or the conversation's own) is open.
pub(crate) fn lesson_gate_open(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    user_id: &str,
    conversation_id: &str,
) -> bool {
    let default = crate::facade(factory).conf().assist.memory_default;
    match crate::memory::gate(facade, user_id, Some(conversation_id), default) {
        Ok(gate) => gate.effective(),
        Err(error) => {
            tracing::warn!("the memory gate of {user_id} could not be read, so no lesson was kept: {error}");
            false
        }
    }
}

/// An approved write its tool will not run after all (the presenter it was for is paused, or no longer the
/// requester's to direct): Failed with why, so the approval is never run later.
pub fn not_run(ctx: &mut TurnContext<'_>, approval_id: &str, why: &str) {
    settle(
        ctx,
        approval_id,
        &[ApprovalStatus::Approved],
        ApprovalStatus::Failed,
        &json!({"notRun": why}),
    );
}

/// The user edited the call of `view`, and it runs as they saw it: the leave to change its document, as [`decide`] gives it
/// with a call that is approved as it was asked.
pub fn edited_grant(ctx: &TurnContext<'_>, facade: &EntityFacade, view: &ApprovalView) {
    let Some(run) = ctx.run else { return };
    if view.snapshot["grants"] != json!(true) || view.decision_user_id.as_deref() != Some(view.user_id.as_str()) {
        return;
    }
    let _lifted = fence::lift();
    if let Err(error) = quietly(|| in_tx(facade, || grant::give(facade, view, &run.conversation_id))) {
        tracing::error!("the leave of approval {} was not kept: {error}", view.approval_id);
    }
}

/// Record a conflict found before an approved write ran: the record changed since the snapshot, so nothing ran.
pub fn conflict(ctx: &mut TurnContext<'_>, approval_id: &str, conflicts: &Json) {
    settle(
        ctx,
        approval_id,
        &[ApprovalStatus::Approved, ApprovalStatus::Pending],
        ApprovalStatus::Conflict,
        &json!({"conflicts": conflicts}),
    );
}

fn settle(ctx: &mut TurnContext<'_>, approval_id: &str, from: &[ApprovalStatus], to: ApprovalStatus, result: &Json) {
    let Some((_, facade)) = factory_and_facade() else {
        return;
    };
    let holder = ctx.events.holder().clone();
    let run_id = ctx.run.map(|run| run.run_id.clone());
    let _lifted = fence::lift();
    let settled = quietly(|| {
        in_tx(&facade, || {
            if let Some(run_id) = &run_id {
                run::held(&facade, run_id, &holder, Hold::Lease)?;
            }
            move_status(
                &facade,
                approval_id,
                from,
                to,
                vec![("resultJson", Value::string(result.to_string()))],
            )
        })
    });
    match settled {
        Ok(Some(_)) => {}
        Ok(None) => tracing::warn!("approval {approval_id} was not in a state to become {}", to.as_str()),
        Err(error) => tracing::error!("approval {approval_id} could not become {}: {error}", to.as_str()),
    }
}

/// Where a decision came from (`decisionChannel`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// The Assist drawer of a browser session.
    Drawer,
    /// A chat room's card.
    Chat,
    /// The terminal.
    Tui,
    /// A link to the user's own session (A2A, MCP).
    Link,
    /// A background agent's policy rule.
    Policy,
    /// The conversation's mode ([`mode`]): a plan's file written in Plan.
    Mode,
    /// The user's leave for the document in the conversation ([`grant`]).
    Grant,
    /// Auto-approve ([`auto`]): its classifier, or a rule of its own.
    Auto,
    /// The user's click on a Button a canvas drew (open question 13: the click is the approval).
    Canvas,
    /// A confirmation number from a registered mesh address inside its unlocked admin session
    /// (plans/archive/Chat-Mesh.md §4.5, §4.6): [`Decider::mesh`] only.
    Mesh,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Drawer => "drawer",
            Channel::Chat => "chat",
            Channel::Tui => "tui",
            Channel::Link => "link",
            Channel::Policy => "policy",
            Channel::Mode => "mode",
            Channel::Grant => "grant",
            Channel::Auto => "auto",
            Channel::Canvas => "canvas",
            Channel::Mesh => "mesh",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Channel::Drawer, Channel::Chat, Channel::Tui, Channel::Link]
            .into_iter()
            .find(|channel| channel.as_str() == text.trim())
    }
}

/// Who decides an approval, and through what. Made only from the request in progress ([`Decider::from_request`]), from
/// an unlocked mesh admin session ([`Decider::mesh`]), or by the evaluation harness and the tests for a scripted user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decider {
    user_id: String,
    channel: Channel,
    /// They confirmed who they are a moment ago by other means than the session's sign-in (a ticket), or are no person
    /// (a scripted user): [`Decider::confirm`] does not ask.
    confirmed: bool,
}

impl Decider {
    /// The holder of mesh admin session `session_id` deciding by a confirmation number from its registered address
    /// (plans/archive/Chat-Mesh.md §4.5, decided 2026-12-01): only while the session is open and its address has admin
    /// on (`moqui_core::service::mesh_admin::session_holder`), so it lapses with the session; never in an agent's run's
    /// context. The decision is the session's user's, on their own approvals.
    ///
    /// # Errors
    ///
    /// Why it may not decide.
    pub fn mesh(facade: &EntityFacade, session_id: &str) -> Result<Self, String> {
        let refused = || "an approval is decided over a mesh only inside an unlocked admin session".to_string();
        if ExecutionContext::with_current(|ec| ec.agent_origin().is_some() || ec.mesh_origin().is_some())
            .unwrap_or(true)
        {
            return Err(refused());
        }
        let now = jiff::Timestamp::now().as_millisecond();
        match moqui_core::service::mesh_admin::session_holder(facade, session_id, now) {
            Ok(Some((user_id, _address))) if !user_id.is_empty() => Ok(Self {
                user_id,
                channel: Channel::Mesh,
                confirmed: false,
            }),
            Ok(_) => Err(refused()),
            Err(error) => Err(format!("the mesh admin session was not read: {error}")),
        }
    }

    /// The current user deciding through the request in progress: a browser render authenticated by its session
    /// cookie whose transition presented a valid session token (the drawer, a chat card, a link; `channel` says
    /// which, the drawer by default), or the terminal client. Refused for a header-authenticated request (Basic,
    /// `api_key`, `login_key`), an agent's own screen session, `agent-apps`, internal code (a job, a service called
    /// from Rust) and any context an agent's run works in, so an A2A, MCP or REST caller, or the agent itself, can
    /// never decide.
    ///
    /// # Errors
    ///
    /// Why the request may not decide.
    pub fn from_request(channel: Option<Channel>) -> Result<Self, String> {
        let refused =
            || "an approval is decided only by its user in the app: a browser session or the terminal".to_string();
        if ExecutionContext::with_current(|ec| ec.agent_origin().is_some() || ec.mesh_origin().is_some())
            .unwrap_or(true)
        {
            return Err(refused());
        }
        let user_id = moqui_core::user::current_user_id()
            .ok()
            .flatten()
            .filter(|id| !id.is_empty())
            .ok_or_else(refused)?;
        let channel = match moqui_core::screen::interactive_request() {
            Some(moqui_core::screen::InteractiveRequest::Terminal) => Channel::Tui,
            Some(moqui_core::screen::InteractiveRequest::Browser) => match channel {
                Some(channel @ (Channel::Drawer | Channel::Chat | Channel::Link)) => channel,
                _ => Channel::Drawer,
            },
            None => return Err(refused()),
        };
        Ok(Self {
            user_id,
            channel,
            confirmed: false,
        })
    }

    /// [`Decider::from_request`], or for a request signed in by a `login_key` (the terminal pane over `moqui tui
    /// --server`) that carries a decider ticket given to the same user and key after they confirmed who they are
    /// ([`ticket`], plans/archive/LLM-A2A-Assist2.md AS18): the terminal's. A key without a ticket, a ticket of another user or
    /// key, an expired one, Basic or `api_key`, and any context an agent's run works in stay refused.
    ///
    /// # Errors
    ///
    /// Why the request may not decide.
    pub fn from_request_or_ticket(channel: Option<Channel>, decider_ticket: Option<&str>) -> Result<Self, String> {
        let refused = match Self::from_request(channel) {
            Ok(decider) => return Ok(decider),
            Err(refused) => refused,
        };
        let Some(decider_ticket) = decider_ticket.map(str::trim).filter(|text| !text.is_empty()) else {
            return Err(refused);
        };
        if ExecutionContext::with_current(|ec| ec.agent_origin().is_some()).unwrap_or(true) {
            return Err(refused);
        }
        let Some(key_hash) = key_login_hash() else {
            return Err(refused);
        };
        let user_id = moqui_core::user::current_user_id()
            .ok()
            .flatten()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| refused.clone())?;
        if ticket::holds(decider_ticket, &user_id, &key_hash) {
            Ok(Self {
                confirmed: ticket::is_recent(decider_ticket),
                user_id,
                channel: Channel::Tui,
            })
        } else {
            Err(format!(
                "{refused}; the terminal's confirmation is not valid for this sign-in, or it expired"
            ))
        }
    }

    /// A scripted user's decision: the evaluation harness and the tests, never a request.
    pub(crate) fn scripted(user_id: &str, channel: Channel) -> Self {
        Self {
            user_id: user_id.to_string(),
            channel,
            confirmed: true,
        }
    }

    /// A person as a request of theirs makes one, for the tests of what their approval asks.
    #[cfg(test)]
    pub(crate) fn person(user_id: &str, channel: Channel) -> Self {
        Self {
            confirmed: false,
            ..Self::scripted(user_id, channel)
        }
    }

    /// Asks the person for the sign-in that approving `view` asks for ([`SignIn`]). Over a mesh there is none to have.
    ///
    /// # Errors
    ///
    /// [`DecideError::SignIn`] when it is not recent, with the answer's header set, on which the client asks and sends
    /// the decision again; [`DecideError::Refused`] over a mesh.
    pub(crate) fn confirm(&self, view: &ApprovalView) -> Result<(), DecideError> {
        let sign_in = view.sign_in();
        if self.confirmed || sign_in == SignIn::None {
            return Ok(());
        }
        if self.channel == Channel::Mesh {
            return Err(DecideError::Refused(
                "this is approved in the app, where a recent sign-in is asked for".to_string(),
            ));
        }
        sign_in.confirm()
    }

    pub fn user_id(&self) -> &str {
        &self.user_id
    }

    pub fn channel(&self) -> Channel {
        self.channel
    }
}

/// The hash of the `login_key` the request in progress signed in by, when it has one: the terminal pane over `moqui tui
/// --server`, the desktop and mobile clients ([`ticket`]).
#[must_use]
pub fn key_login_hash() -> Option<String> {
    moqui_core::web::current_request()
        .and_then(|request| request.header("login_key").map(str::to_string))
        .filter(|key| !key.is_empty())
        .and_then(|key| moqui_core::user::hash_login_key(&key).ok())
}

/// A decision of the user.
#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    /// Run it. `arguments` are the user's edits of a service or tool call's arguments (the card's argument editor):
    /// they replace the proposed ones, and the hash is bound to them; the tool checks them again before it runs them.
    /// A screen write is edited in the screen instead.
    Approve { arguments: Option<Json> },
    /// Approve a plan, and work in `mode` from here on ([`mode`]); [`Decision::Approve`] of a plan is Manual. Its
    /// rejection keeps planning, with the feedback. `arguments` are the user's edits of the plan.
    ApprovePlan { mode: Mode, arguments: Option<Json> },
    /// Do not run it; the feedback is the agent's next task, with what the client says was `pasted` into it.
    Reject { feedback: String, pasted: Vec<String> },
    /// Edit in screen: the user's page gets the proposed values and the user saves it themselves.
    Edit,
}

impl Decision {
    pub fn as_str(&self) -> &'static str {
        match self {
            Decision::Approve { .. } | Decision::ApprovePlan { .. } => "approve",
            Decision::Reject { .. } => "reject",
            Decision::Edit => "edit",
        }
    }
}

/// What [`decide`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decided {
    pub approval_id: String,
    pub status: ApprovalStatus,
    /// The hand-off watch an Edit in screen made.
    pub handoff_id: Option<String>,
}

/// Why a decision was not taken.
#[derive(Clone, Debug, PartialEq)]
pub enum DecideError {
    /// No approval of that id for this user: someone else's is not named.
    NotFound,
    /// It may not be decided (already decided, expired, its run ended, a decision it does not take): why.
    Refused(String),
    /// It asks for a recent sign-in ([`Decider::confirm`]): the client asks for one and sends the decision again.
    SignIn(String),
    Failed(String),
}

impl std::fmt::Display for DecideError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecideError::NotFound => f.write_str("there is no such approval"),
            DecideError::Refused(text) | DecideError::SignIn(text) | DecideError::Failed(text) => f.write_str(text),
        }
    }
}

impl From<Error> for DecideError {
    fn from(error: Error) -> Self {
        DecideError::Failed(error.to_string())
    }
}
impl DecideError {
    /// Record it in the current context's messages: a failure (a database error) as a fault, which a client retries;
    /// the others as refusals (MD5-5).
    pub fn record(&self) {
        let text = self.to_string();
        let failed = matches!(self, DecideError::Failed(_));
        moqui_core::context::ExecutionContext::with_current(|ctx| {
            if failed {
                ctx.message().add_fault(text);
            } else {
                ctx.message().add_error(text);
            }
        });
    }
}

/// Decide an approval as `decider`: only its user, only while it is Pending, not expired and its run waits for it.
/// Approve and Reject are moved conditionally (a second decision is refused) and given to the run as input, which
/// resumes it; Edit hands the write to the user's screen ([`handoff`]) and the run waits for the save.
///
/// # Errors
///
/// [`DecideError::NotFound`] for another user's approval or none, [`DecideError::Refused`] when it cannot be decided,
/// [`DecideError::SignIn`] when approving it asks for a recent sign-in ([`SignIn`]).
pub fn decide(
    factory: &Arc<ExecutionContextFactory>,
    approval_id: &str,
    decider: &Decider,
    decision: &Decision,
) -> Result<Decided, DecideError> {
    let facade = run::facade_of(factory)?;
    suspended(&facade, || {
        quietly(|| decide_in(factory, &facade, approval_id, decider, decision))
    })
}

/// `body` with any transaction in place suspended, so what it writes commits before the run it resumes reads it (a
/// decision from a transition's actions, inside the transition's transaction).
pub(crate) fn suspended<T>(
    facade: &EntityFacade,
    body: impl FnOnce() -> Result<T, DecideError>,
) -> Result<T, DecideError> {
    let tx = facade.transactions_for(APPROVAL)?;
    let mut out = None;
    tx.run(
        moqui_core::transaction::TransactionAttribute::IgnoreSuspend,
        None,
        || {
            out = Some(body());
            Ok(())
        },
    )?;
    out.unwrap_or_else(|| Err(DecideError::Failed("the decision did not run".to_string())))
}

/// Whether the current user (the decider, through [`moqui_core::user::as_user`]), a room member deciding a chat run's
/// approval who is not its requester, may make the held write themselves (SEC-AI-01, the user's decision on question
/// 12): a screen write's path for this user
/// (`path_permitted`, the check the run made for the requester before it asked), a service's own permission
/// ([`crate::tools::catalog::user_permitted`]). Any other write (another system's tool, an add-on's, a change set) has no
/// check of the decider's, so only its requester approves it. The write still runs as the requester; the approval keeps
/// both, `userId` the requester and `decidedByUserId` the decider.
///
/// # Errors
///
/// Why the decider may not approve it.
pub(crate) fn decider_may_write(
    factory: &Arc<ExecutionContextFactory>,
    target_kind: TargetKind,
    target_name: &str,
    args: &Json,
) -> Result<(), String> {
    let refused =
        |what: &str| format!("you may not run {what} yourself, so only the person who asked the agent may approve it");
    match target_kind {
        TargetKind::Screen => {
            let write: crate::screen::PendingWrite =
                serde_json::from_value(args.clone()).map_err(|_| refused("this write"))?;
            let path = write.url.split('?').next().unwrap_or(&write.url);
            match moqui_core::screen::path_permitted(factory, &crate::screen::root_screen(factory), path) {
                Ok(true) => Ok(()),
                _ => Err(refused(write.held["transition"].as_str().unwrap_or("this write"))),
            }
        }
        TargetKind::Service => moqui_core::service::call::ToolService::of(target_name)
            .map_err(|_| refused(target_name))
            .and_then(|service| crate::tools::catalog::user_permitted(&service).map_err(|_| refused(target_name))),
        TargetKind::ScreenTool => crate::tools::screen_tool::may_run(factory, args).map_err(|_| refused(target_name)),
        TargetKind::Tool | TargetKind::File | TargetKind::Plan | TargetKind::Landing => Err(refused(target_name)),
    }
}

fn decide_in(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    approval_id: &str,
    decider: &Decider,
    decision: &Decision,
) -> Result<Decided, DecideError> {
    // an agent's chat user decides nothing: a remote member's write in its turn is its own run's, which a person in
    // the room decides (crate::remote_member)
    if crate::chat::is_chat_user(facade, &decider.user_id)? {
        return Err(DecideError::NotFound);
    }
    let view = match load_for_owner(facade, approval_id, &decider.user_id)? {
        Some(view) => view,
        // answered question 12: a chat run's card is decided by any human who may post in its room, never an agent; an
        // approval only by one who may make the write themselves (SEC-AI-01, decider_may_write below)
        None if decider.channel == Channel::Chat => {
            crate::chat::room_approval(facade, approval_id, &decider.user_id)?.ok_or(DecideError::NotFound)?
        }
        None => return Err(DecideError::NotFound),
    };
    if view.status != ApprovalStatus::Pending {
        return Err(DecideError::Refused(format!(
            "this approval was decided already: it is {}",
            view.status.as_str()
        )));
    }
    // a room's card and a mesh's line have not the whole of it, and an approval is for what was shown
    let in_short = matches!(decider.channel, Channel::Mesh | Channel::Chat);
    if view.target_kind.is_shown_in_short() && in_short && decision.as_str() == "approve" {
        return Err(DecideError::Refused(
            "this is approved where the whole of it shows: the person who asked opens the conversation in Assist"
                .to_string(),
        ));
    }
    // a screen tool's card edits what the call gives the tool, never the tool or its page
    let edited;
    let decision = match decision {
        Decision::Approve {
            arguments: Some(arguments),
        } if view.target_kind == TargetKind::ScreenTool => {
            if !arguments.is_object() {
                return Err(DecideError::Refused("the arguments are an object".to_string()));
            }
            let mut args = view.args.clone();
            args["arguments"] = arguments.clone();
            // refused while it waits: approving it lets the agent go on with the document the card names
            crate::tools::screen_tool::check_edit(factory, &view, &args).map_err(DecideError::Refused)?;
            edited = Decision::Approve { arguments: Some(args) };
            &edited
        }
        decision => decision,
    };
    let now = run::now_millis();
    let run = run::load_run(facade, &view.run_id)?;
    let waiting = run.filter(|run| {
        run.state.is_paused()
            && run.pause_kind == Some(PauseKind::Approval)
            && run.pause_ref.as_deref() == Some(approval_id)
    });
    let expired = view.expires.is_some_and(|at| at <= now);
    let (false, Some(run)) = (expired, waiting) else {
        expire_one(factory, facade, &view)?;
        return Err(DecideError::Refused(
            if expired && view.target_kind == TargetKind::Plan {
                "this plan waited too long for an approval; it is kept, so ask the agent to present it again"
                    .to_string()
            } else if expired {
                "this approval expired, so nothing was saved".to_string()
            } else {
                "the agent no longer waits for this approval, so nothing was saved".to_string()
            },
        ));
    };
    let mut fields: Vec<(&str, Value)> = vec![
        ("decidedByUserId", Value::string(&decider.user_id)),
        ("decisionDate", run::stamp(now)),
        ("decisionChannel", Value::string(decider.channel.as_str())),
    ];
    // a room member who is not the requester (answered question 12) approves the write as it stands, when they may make
    // it themselves (SEC-AI-01), or rejects it: no edited arguments, no hand-off to their own page, and their rejection
    // gives the agent no task
    let member = view.user_id != decider.user_id;
    if member {
        let edits = match decision {
            Decision::Approve { arguments } | Decision::ApprovePlan { arguments, .. } => {
                arguments.as_ref().is_some_and(|edited| *edited != view.args)
            }
            Decision::Edit => true,
            Decision::Reject { .. } => false,
        };
        if edits {
            return Err(DecideError::Refused(
                "only the person who asked the agent may change what it writes (edited arguments, Edit in screen)"
                    .to_string(),
            ));
        }
        // SEC-AI-01 (the user's decision): a member approves only a write they may make themselves
        if decision.as_str() == "approve" {
            let permitted = moqui_core::user::as_user(&decider.user_id, || {
                decider_may_write(factory, view.target_kind, &view.target_name, &view.args)
            });
            if let Err(why) = permitted.unwrap_or_else(|| Err("you may not approve this write".to_string())) {
                return Err(DecideError::Refused(why));
            }
        }
    }
    let next = next_mode(facade, &view, decision)?;
    let (to, text) = match decision {
        Decision::Edit if view.target_kind == TargetKind::Plan => {
            return Err(DecideError::Refused(
                "a plan is not edited in a screen: change its file, or send it back with what to change".to_string(),
            ));
        }
        Decision::Edit => return handoff::start(factory, facade, &view, &run, decider),
        Decision::Approve { arguments } | Decision::ApprovePlan { arguments, .. } => {
            if let Some(edited) = arguments.as_ref().filter(|edited| **edited != view.args) {
                if view.target_kind == TargetKind::Screen {
                    return Err(DecideError::Refused(
                        "a screen write is edited in the screen: use Edit in screen".to_string(),
                    ));
                }
                if view.target_kind == TargetKind::Landing {
                    return Err(DecideError::Refused(
                        "a landing is approved as it was shown: reject it, and say what to change".to_string(),
                    ));
                }
                // a plan that does not read is refused while it still waits: approving it would end Plan
                if view.target_kind == TargetKind::Plan {
                    crate::tools::plan::check_edit(&view.args, edited).map_err(DecideError::Refused)?;
                }
                let tool_name = tool_name_of(facade, &view.tool_call_id)?;
                let hash = approval_hash(
                    &view.user_id,
                    &view.agent_id,
                    &tool_name,
                    view.target_kind,
                    &view.target_name,
                    edited,
                );
                let mut snapshot = view.snapshot.clone();
                snapshot["edited"] = json!(true);
                snapshot["proposedArgs"] = view.args.clone();
                fields.push(("argumentsJson", Value::string(edited.to_string())));
                fields.push(("argumentsHash", Value::string(hash)));
                fields.push(("snapshotJson", Value::string(snapshot.to_string())));
            }
            (ApprovalStatus::Approved, "approved")
        }
        Decision::Reject { feedback, pasted } => {
            if !member && !feedback.trim().is_empty() {
                fields.push(("reason", Value::string(feedback.trim())));
                if let Some(Json::String(words)) = auto::shown::said(feedback.trim(), pasted).get("words") {
                    fields.push(("reasonWords", Value::string(words)));
                }
            }
            (ApprovalStatus::Rejected, "rejected")
        }
    };
    // who may not approve it was told so; the act is asked for as the person's own would be
    if to == ApprovalStatus::Approved {
        decider.confirm(&view)?;
    }
    let mut sink = EventSink::new(factory, facade, &view.run_id, &view.user_id);
    let feedback = match decision {
        Decision::Reject { .. } if member => None,
        Decision::Reject { feedback, .. } => Some(feedback.trim().to_string()).filter(|text| !text.is_empty()),
        _ => None,
    };
    let fields_edited = fields.iter().any(|(name, _)| *name == "argumentsJson");
    in_tx(facade, || {
        if move_status(facade, approval_id, &[ApprovalStatus::Pending], to, fields)?.is_none() {
            return Ok(false);
        }
        if let Some(next) = next {
            mode::choose(facade, &run.conversation_id, next)?;
        }
        // of a call they edited the leave waits until it says what they see (`edited_grant`)
        let edited = matches!(decision, Decision::Approve { arguments: Some(edited) } if *edited != view.args);
        if to == ApprovalStatus::Approved && !member && !edited && view.snapshot["grants"] == json!(true) {
            grant::give(facade, &view, &run.conversation_id)?;
        }
        // what they wrote with it drives the run as a message does
        if feedback.is_some() || (!member && fields_edited) {
            run::narrow::narrow_by_input(facade, &view.run_id, &view.user_id)?;
        }
        run::add_input(
            facade,
            &view.run_id,
            &view.user_id,
            "AgikDecision",
            text,
            Some(&json!({"approvalId": approval_id, "decision": decision.as_str()})),
            None,
        )?;
        sink.emit(
            "approval.decided",
            json!({"approvalId": approval_id, "toolCallId": view.tool_call_id, "decision": decision.as_str(),
                "status": to.as_str(), "channel": decider.channel.as_str(), "feedback": feedback,
                "mode": next.map(Mode::as_str)}),
        );
        sink.signal(
            json!({"runId": view.run_id, "approvalId": approval_id, "event": "approval.decided",
            "status": to.as_str()}),
        );
        sink.flush()?;
        Ok(true)
    })
    .map_err(DecideError::from)
    .and_then(|moved| {
        if moved {
            Ok(())
        } else {
            Err(DecideError::Refused("this approval was decided already".to_string()))
        }
    })?;
    if let Some(feedback) = &feedback {
        propose_lesson_of(factory, facade, &view, &run.conversation_id, feedback);
    }
    run::resume_paused(factory, facade, &view.run_id)?;
    Ok(Decided {
        approval_id: approval_id.to_string(),
        status: to,
        handoff_id: None,
    })
}

/// The mode an approved plan goes on in; `None` for any other decision. Approving it approves no write.
fn next_mode(facade: &EntityFacade, view: &ApprovalView, decision: &Decision) -> Result<Option<Mode>, DecideError> {
    let next = match (view.target_kind, decision) {
        (TargetKind::Plan, Decision::Approve { .. }) => Mode::Manual,
        (TargetKind::Plan, Decision::ApprovePlan { mode, .. }) => *mode,
        (_, Decision::ApprovePlan { .. }) => {
            return Err(DecideError::Refused("only a plan is approved with a mode".to_string()));
        }
        _ => return Ok(None),
    };
    if next == Mode::Plan {
        return Err(DecideError::Refused(
            "an approved plan is done, not planned: choose manual, or send it back with what to change".to_string(),
        ));
    }
    let agent = run::AgentDef::load(facade, &view.agent_id)?.unwrap_or_default();
    mode::choosable(&agent, next).map_err(DecideError::Refused)?;
    Ok(Some(next))
}

/// The requester rejected a write with feedback (plan 7.5): the feedback becomes a lesson of theirs on the write's screen
/// path or service, Proposed (theirs at once, the site's once an admin approves it). A tool call has no anchor; a
/// failure is logged and the decision stands. Only with the requester's memory gate open (their preference, or the
/// conversation's own): a lesson is something kept for them, as a memory is.
fn propose_lesson_of(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    view: &ApprovalView,
    conversation_id: &str,
    feedback: &str,
) {
    if !lesson_gate_open(factory, facade, &view.user_id, conversation_id) {
        return;
    }
    let Some(anchor) = learn::anchor_of(view) else {
        return;
    };
    let summary = view
        .snapshot
        .get("summary")
        .and_then(Json::as_str)
        .unwrap_or(&view.target_name);
    let trigger = format!("Rejected: {summary}");
    let lesson: String = feedback.chars().take(crate::memory::LESSON_CHARS).collect();
    if let Err(error) = crate::memory::propose_lesson(
        facade,
        &view.user_id,
        &anchor,
        &lesson,
        Some(&trigger),
        Some(conversation_id),
    ) {
        tracing::warn!(
            "the feedback on approval {} was not kept as a lesson: {error}",
            view.approval_id
        );
    }
}

fn tool_name_of(facade: &EntityFacade, tool_call_id: &str) -> Result<String, Error> {
    Ok(facade
        .find(TOOL_CALL)?
        .eq("toolCallId", Value::string(tool_call_id))
        .disable_authz()
        .one()?
        .and_then(|row| text_of(&row, "toolName"))
        .unwrap_or_default())
}

/// Expire the approval of a plan whose wait ran out, with its event, in the transaction in place.
pub(crate) fn expire_plan(facade: &EntityFacade, sink: &mut EventSink, view: &ApprovalView) -> Result<(), Error> {
    let to = ApprovalStatus::Expired;
    if move_status(facade, &view.approval_id, &[ApprovalStatus::Pending], to, Vec::new())?.is_some() {
        sink.emit(
            "approval.decided",
            json!({"approvalId": view.approval_id, "toolCallId": view.tool_call_id, "decision": "expire",
                "status": to.as_str()}),
        );
    }
    Ok(())
}

/// Expire one Pending approval that can no longer be decided, with its event.
fn expire_one(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, view: &ApprovalView) -> Result<(), Error> {
    let mut sink = EventSink::new(factory, facade, &view.run_id, &view.user_id);
    in_tx(facade, || {
        if move_status(
            facade,
            &view.approval_id,
            &[ApprovalStatus::Pending],
            ApprovalStatus::Expired,
            Vec::new(),
        )?
        .is_some()
        {
            sink.emit(
                "approval.decided",
                json!({"approvalId": view.approval_id, "toolCallId": view.tool_call_id, "decision": "expire",
                    "status": ApprovalStatus::Expired.as_str()}),
            );
        }
        // an ended run's events are still its own; a run on another node is that node's to tell
        match sink.flush() {
            Err(error) if run::is_lease_lost(&error) => Ok(()),
            other => other,
        }
    })
}

/// The run ended: its approvals that did not run expire, one that began (Executing) and never recorded what it came to
/// is UnknownOutcome, and its hand-off watches are abandoned, each with its event. In the transaction of the run's
/// end, which gave its lease up.
///
/// # Errors
///
/// Returns an error when the rows cannot be written.
pub(crate) fn expire_for_run(facade: &EntityFacade, sink: &mut EventSink, run_id: &str) -> Result<(), Error> {
    let _lifted = fence::lift();
    close_open(
        facade,
        sink,
        run_id,
        None,
        &[
            ApprovalStatus::Pending,
            ApprovalStatus::Approved,
            ApprovalStatus::HandedOff,
            ApprovalStatus::Executing,
        ],
    )?;
    handoff::abandon_for_run(facade, sink, run_id, "the run ended")
}

/// The newest approval of the run's tool call, if it has one.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(crate) fn of_call(facade: &EntityFacade, run_id: &str, tool_call_id: &str) -> Result<Option<ApprovalView>, Error> {
    Ok(facade
        .find(APPROVAL)?
        .eq("agentRunId", Value::string(run_id))
        .eq("toolCallId", Value::string(tool_call_id))
        .order_by("requestedDate", true)
        .limit(1)
        .disable_authz()
        .list()?
        .values()
        .first()
        .map(ApprovalView::of))
}

/// A tool call the run goes on without (its step stopped while it ran, plans/archive/High-Level-Review.md HL-040): its
/// approval that began is UnknownOutcome, and one that never began (Pending, Approved) expires, each with its event.
/// In the transaction in place.
///
/// # Errors
///
/// Returns an error when the rows cannot be written.
pub(crate) fn close_for_call(
    facade: &EntityFacade,
    sink: &mut EventSink,
    run_id: &str,
    tool_call_id: &str,
) -> Result<(), Error> {
    let _lifted = fence::lift();
    close_open(
        facade,
        sink,
        run_id,
        Some(tool_call_id),
        &[
            ApprovalStatus::Pending,
            ApprovalStatus::Approved,
            ApprovalStatus::Executing,
        ],
    )
}

/// Close the run's approvals (of one tool call, when given) in `statuses`: Executing to UnknownOutcome, the rest to
/// Expired, conditionally, each with its `approval.decided` event.
fn close_open(
    facade: &EntityFacade,
    sink: &mut EventSink,
    run_id: &str,
    tool_call_id: Option<&str>,
    statuses: &[ApprovalStatus],
) -> Result<(), Error> {
    let mut find = facade
        .find(APPROVAL)?
        .eq("agentRunId", Value::string(run_id))
        .condition(Condition::is_in(
            "statusId",
            statuses
                .iter()
                .map(|status| Value::string(status.status_id()))
                .collect(),
        ));
    if let Some(tool_call_id) = tool_call_id {
        find = find.eq("toolCallId", Value::string(tool_call_id));
    }
    let open = find.disable_authz().list()?;
    for row in open.values() {
        let view = ApprovalView::of(row);
        // an Allow once waits for its call past the run that was denied ([`auto::denied`])
        if view.tool_call_id.is_empty() && view.status == ApprovalStatus::Approved {
            continue;
        }
        // a write that began may have committed: it is never reported as not run, and never runs again
        let (to, decision, fields) = if view.status == ApprovalStatus::Executing {
            (
                ApprovalStatus::UnknownOutcome,
                "lost",
                vec![(
                    "resultJson",
                    Value::string(json!({"error": "unknown_outcome"}).to_string()),
                )],
            )
        } else {
            (ApprovalStatus::Expired, "expire", Vec::new())
        };
        if move_status(facade, &view.approval_id, &[view.status], to, fields)?.is_some() {
            sink.emit(
                "approval.decided",
                json!({"approvalId": view.approval_id, "toolCallId": view.tool_call_id, "decision": decision,
                    "status": to.as_str()}),
            );
        }
    }
    Ok(())
}
