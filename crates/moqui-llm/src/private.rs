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

//! Private conversations (plans/archive/Self-Audit.md, "Private conversations"): the one place that says whether a conversation is
//! private and where its words may go. Its user makes it so and takes it back at any time
//! (`AgentConversation.isPrivate`, the drawer's and the terminal's `private` call). A worker's conversation carries no mark
//! of its own: it is private while its manager's is.
//!
//! - **Its model.** While a local model can take its calls they go to that, whatever its agent is bound to
//!   ([`crate::run::model::of_run_kept`]). With none they go elsewhere, but only to the endpoint its user was told of
//!   (`privateToEndpoint`, [`Privacy::may_go`]): the step that would send it anywhere else sends nothing, keeps that place
//!   and says so, and the user's next message goes on. This is softer than `AgentConversation.localOnly`, which never lets
//!   a conversation out and which taking private back sets ([`take_back`]).
//! - **Calls beside its model's** (a feature's model in a tool, an image to make, dictation, reading aloud, a text action)
//!   go to a local endpoint or the one told, or are not made ([`crate::LlmFacade::resolve`]).
//! - **Another system** (a remote agent, an MCP server, a git host) gets nothing without its user's yes to that very call
//!   ([`must_ask`], [`outside`]): no mode, policy or leave gives it.

use moqui_core::context::ExecutionContext;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use crate::approval::{self, ApprovalRequest, ApprovalStatus, ChangeRow, PreviewMode, Requested, Resumed, TargetKind};
use crate::registry::Target;
use crate::run::context::TurnContext;
use crate::run::wall::Place;
use crate::run::{load_run, quietly, CONVERSATION};
use crate::tools::format::ToolError;
use crate::tools::{AgentTool, Classification, ToolInput, ToolOutcome};
use crate::{flag_of, text_of};

/// The error code of a run that stopped before it sent a private conversation to a model elsewhere.
pub(crate) const TOLD_CODE: &str = "private_remote";

/// The private conversation whose words a call has: its own, or its manager's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Privacy {
    pub conversation_id: String,
    /// The endpoint elsewhere its user was told of ([`Place::endpoint`]).
    told: Option<String>,
}

impl Privacy {
    /// What the row of a conversation says of itself.
    pub(crate) fn of_row(row: &EntityValue) -> Option<Self> {
        (flag_of(row, "isPrivate") == Some(true)).then(|| Self {
            conversation_id: text_of(row, "conversationId").unwrap_or_default(),
            told: text_of(row, "privateToEndpoint"),
        })
    }

    /// One that is to come, whose user was `told` of an endpoint elsewhere or of none.
    pub(crate) fn to_come(told: Option<String>) -> Self {
        Self {
            conversation_id: String::new(),
            told,
        }
    }

    /// Whether its words may go to `target`: a local endpoint, or the one its user was told of.
    pub(crate) fn may_go(&self, target: &Target) -> bool {
        target.endpoint.local || self.told.as_deref() == Some(Place::of(target).endpoint.as_str())
    }

    /// The endpoint its user was told of, as [`crate::CompleteRequest::kept_to`] names one; empty, which is none, before.
    pub(crate) fn told_place(&self) -> &str {
        self.told.as_deref().unwrap_or_default()
    }

    /// Whether its user was told that it goes to an endpoint elsewhere.
    pub(crate) fn is_told(&self) -> bool {
        self.told.is_some()
    }
}

fn row_of(facade: &EntityFacade, conversation_id: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .disable_authz()
        .one()
}

/// What makes the conversation private: its own mark, or that of the one whose run made it.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(crate) fn of(facade: &EntityFacade, conversation_id: &str) -> Result<Option<Privacy>, Error> {
    let Some(row) = row_of(facade, conversation_id)? else {
        return Ok(None);
    };
    if let Some(own) = Privacy::of_row(&row) {
        return Ok(Some(own));
    }
    let Some(parent) = text_of(&row, "parentRunId") else {
        return Ok(None);
    };
    // a manager that is gone tells nothing: its worker's run fails by that (`Standing::of`)
    let Some(manager) = load_run(facade, &parent)? else {
        return Ok(None);
    };
    Ok(row_of(facade, &manager.conversation_id)?.and_then(|row| Privacy::of_row(&row)))
}

/// Whether the conversation is private; one that cannot be read counts as private, which is logged.
pub(crate) fn is_private(facade: &EntityFacade, conversation_id: &str) -> bool {
    quietly(|| of(facade, conversation_id)).map_or_else(
        |error| {
            tracing::error!("conversation {conversation_id} could not be read, so it counts as private: {error}");
            true
        },
        |privacy| privacy.is_some(),
    )
}

/// Whether the run is of a private conversation, as [`is_private`].
pub(crate) fn run_is_private(facade: &EntityFacade, run_id: &str) -> bool {
    match quietly(|| load_run(facade, run_id)) {
        Ok(Some(run)) => !run.conversation_id.is_empty() && is_private(facade, &run.conversation_id),
        Ok(None) => false,
        Err(error) => {
            tracing::error!("agent run {run_id} could not be read, so it counts as private: {error}");
            true
        }
    }
}

/// What a call made beside the steps of run `run_id` (a service its tool calls) goes by.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(crate) fn of_run(facade: &EntityFacade, run_id: &str) -> Result<Option<Privacy>, Error> {
    quietly(|| match load_run(facade, run_id)? {
        Some(run) if !run.conversation_id.is_empty() => of(facade, &run.conversation_id),
        _ => Ok(None),
    })
}

/// A conversation that starts private, and the endpoint its user was told of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Start {
    pub told: Option<String>,
}

impl Start {
    /// What makes a new conversation private: its user's `asked`, or that a private one's run starts it, whose words it
    /// has.
    pub(crate) fn of(facade: &EntityFacade, asked: Option<&Start>) -> Result<Option<Start>, Error> {
        if let Some(asked) = asked {
            return Ok(Some(asked.clone()));
        }
        let Some(run_id) = crate::run::model::context_run() else {
            return Ok(None);
        };
        Ok(of_run(facade, &run_id)?.map(|privacy| Start { told: privacy.told }))
    }

    pub(crate) fn set_on(&self, row: &mut EntityValue) {
        row.set("isPrivate", Value::string("Y"));
        row.set("privateDate", moqui_core::user::now_value());
        if let Some(told) = &self.told {
            row.set("privateToEndpoint", Value::string(told));
        }
    }
}

/// Make the conversation private from now on, its user told of `target` where that is elsewhere, and clear what analysis
/// and the content log have of it.
///
/// # Errors
///
/// Returns an error when the rows cannot be read or written.
pub(crate) fn make(facade: &EntityFacade, conversation_id: &str, target: Option<&Target>) -> Result<(), Error> {
    write(
        facade,
        conversation_id,
        [
            ("isPrivate", Value::string("Y")),
            ("privateDate", moqui_core::user::now_value()),
            ("privateToEndpoint", place(target).map_or(Value::Null, Value::string)),
        ],
    )?;
    let user_id = row_of(facade, conversation_id)?.and_then(|row| text_of(&row, "userId"));
    crate::retention::forget(facade, conversation_id, &user_id.unwrap_or_default())
}

/// Its user takes private back. What was said while it was private stays with local models, as the next message would send
/// all of it out; not so when it went elsewhere already, as its user was told.
///
/// # Errors
///
/// Returns an error when the row cannot be read or written.
pub(crate) fn take_back(facade: &EntityFacade, conversation_id: &str) -> Result<(), Error> {
    let went = row_of(facade, conversation_id)?
        .and_then(|row| Privacy::of_row(&row))
        .is_some_and(|privacy| privacy.is_told());
    write(
        facade,
        conversation_id,
        [
            ("isPrivate", Value::string("N")),
            ("privateDate", Value::Null),
            ("privateToEndpoint", Value::Null),
        ],
    )?;
    if !went {
        crate::run::model::hold_local(facade, conversation_id)?;
    }
    Ok(())
}

/// Its user is told that the conversation goes to `target` from the next message on.
///
/// # Errors
///
/// Returns an error when the row cannot be written.
pub(crate) fn tell(facade: &EntityFacade, privacy: &Privacy, target: &Target) -> Result<(), Error> {
    let told = place(Some(target)).map_or(Value::Null, Value::string);
    write(facade, &privacy.conversation_id, [("privateToEndpoint", told)])
}

/// What its user is told with [`tell`].
pub(crate) fn told_text(target: &Target) -> String {
    format!(
        "This conversation is private and no local model can answer now, so it would go to {} at {}, which is not on this \
         server. Nothing was sent. Send your message again to go on with that model; the conversation stays out of analysis \
         and is still deleted after its few days.",
        target.model.name, target.endpoint.id
    )
}

/// What names `target` in [`Start::told`], where it is elsewhere.
pub(crate) fn place(target: Option<&Target>) -> Option<String> {
    target
        .filter(|target| !target.endpoint.local)
        .map(|target| Place::of(target).endpoint)
}

fn write<const N: usize>(
    facade: &EntityFacade,
    conversation_id: &str,
    fields: [(&str, Value); N],
) -> Result<(), Error> {
    facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(conversation_id))
        .disable_authz()
        .update_all(fields.map(|(name, value)| (name.to_string(), value)))?;
    Ok(())
}

/// Why the user decides a call to another system, on its card and for Auto-approve.
const ASKS: &str = "This conversation is private, and this call sends text of it to another system.";

/// Whether the call is made in a private conversation.
pub(crate) fn in_private(ctx: &TurnContext<'_>) -> bool {
    let Some(run) = ctx.run else {
        return false;
    };
    let facade = ExecutionContext::with_current(|ec| ec.factory().entity()).flatten();
    facade.is_none_or(|facade| is_private(&facade, &run.conversation_id))
}

/// `request` as only its user decides it, when it would take words of a private conversation to another system.
pub(crate) fn must_ask(ctx: &TurnContext<'_>, request: &ApprovalRequest) -> Option<ApprovalRequest> {
    let goes_out = request.outside_read || request.classification == Classification::External;
    (goes_out && in_private(ctx)).then(|| ApprovalRequest {
        always_asks: true,
        asks: Some(ASKS.to_string()),
        document: None,
        ..request.clone()
    })
}

/// What a read of another system comes to in a private conversation, where `run` makes the call with the arguments given:
/// its user is asked first, with what would be sent, and an answer the call paused for once it ran is the tool's own.
/// None for any other call. A write that goes out asks by itself ([`must_ask`]).
pub(crate) fn outside(
    ctx: &mut TurnContext<'_>,
    tool: &dyn AgentTool,
    args: &Json,
    input: Option<&ToolInput>,
    run: &mut dyn FnMut(&mut TurnContext<'_>, Json) -> ToolOutcome,
) -> Option<ToolOutcome> {
    let spec = tool.spec();
    if !spec.goes_out || spec.to_model || !spec.classification.is_read() || !in_private(ctx) {
        return None;
    }
    let approval_id = if input.is_some() {
        let view = match approval::for_call(ctx) {
            Ok(Some(view)) => view,
            // it was asked for nothing: the conversation became private while the call waited for something else
            Ok(None) => return None,
            Err(error) => return Some(ToolOutcome::Failed(error.to_string())),
        };
        if view.status == ApprovalStatus::Executed {
            return None;
        }
        match approval::resumed(&view) {
            Ok(Resumed::Approved) => view.approval_id,
            Ok(Resumed::Done(text) | Resumed::HandedOff(text)) => return Some(ToolOutcome::text(text)),
            Ok(Resumed::Waiting(pause)) => return Some(ToolOutcome::Pause(pause)),
            Err(error) => return Some(ToolOutcome::Failed(error.to_string())),
        }
    } else {
        match approval::request(ctx, &request_of(tool, args)) {
            Requested::Pause(pause) => return Some(ToolOutcome::Pause(pause)),
            Requested::Refused(why) => return Some(ToolError::new("private", why).outcome()),
            Requested::Denied(why) => return Some(ToolOutcome::Failed(why)),
            Requested::Approved(grant) => grant.approval_id,
        }
    };
    if let Err(why) = approval::begin(ctx, &approval_id, args) {
        return Some(ToolOutcome::text(why));
    }
    let outcome = run(ctx, args.clone());
    let failed = matches!(outcome, ToolOutcome::Failed(_));
    approval::finish(ctx, &approval_id, !failed, &json!({ "read": tool.spec().name }));
    Some(outcome)
}

fn request_of(tool: &dyn AgentTool, args: &Json) -> ApprovalRequest {
    let name = &tool.spec().name;
    let changes = args
        .as_object()
        .into_iter()
        .flatten()
        .map(|(field, value)| ChangeRow {
            field: field.clone(),
            label: field.clone(),
            proposed: match value {
                _ if crate::tools::data::secret_name(field) => "(left out)".to_string(),
                Json::String(text) => crate::tools::format::cut(text, 2000),
                other => crate::tools::format::cut(&other.to_string(), 2000),
            },
            ..ChangeRow::default()
        })
        .collect();
    let what = tool.title(args).map(|title| format!(": {title}")).unwrap_or_default();
    ApprovalRequest {
        target_kind: TargetKind::Tool,
        target_name: name.clone(),
        classification: Classification::External,
        args: args.clone(),
        summary: format!("Ask another system with {name}{what}"),
        changes,
        preview: PreviewMode::None,
        outside_read: true,
        ..ApprovalRequest::default()
    }
}

#[cfg(test)]
#[path = "private_tests.rs"]
mod tests;
