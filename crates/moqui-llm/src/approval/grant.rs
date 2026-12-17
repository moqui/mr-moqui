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

//! A user's leave for an agent to change one document in one conversation (`AgentDocumentGrant`).
//!
//! The first change a tool with a `document` makes asks the user, as every write does; approving it lets the agent change
//! that document, on that screen and in that conversation, without asking again. The tool is held to the document as it
//! runs ([`moqui_core::screen::agent_tools`]), so the leave is for nothing else. It is asked for only where the user sits
//! at the conversation and can end it (the drawer and the terminal), never for a tool that deletes, and it is looked up in [`super::request`] after the
//! mode, so Plan refuses the change whatever was allowed.
//!
//! A worker is given none: its conversation is not one its user sits at, and the list of what they allowed is not seen
//! there, so each change of a worker's asks.
//!
//! It ends when the user ends it ([`end`]) or the conversation is archived. It does not cover a change made when someone
//! outside sees the document who did not when the user was last asked, or when that cannot be told ([`super::audience`]):
//! the user is asked again, and their answer renews it for those who see it then.

use moqui_core::entity::{fence, EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use super::audience::Audience;
use super::{mode, ApprovalView};
use crate::prompt::Surface;
use crate::run::context::TurnContext;
use crate::run::{self, quietly};
use crate::tools::Classification;
use crate::{millis_of, text_of};

pub(crate) const GRANT: &str = "moqui.agent.AgentDocumentGrant";

/// The document a write changes, by a tool that changes nothing else: what a grant is given for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentAsk {
    /// The location of the screen the tool is of.
    pub screen_location: String,
    /// The document's id field and its id.
    pub field: String,
    pub id: String,
    /// What the user calls it.
    pub title: String,
    pub audience: Audience,
}

impl DocumentAsk {
    /// What the card shows of it: who sees the document by name, never the keys.
    pub(super) fn card(&self) -> Json {
        let outside: Vec<&str> = self.audience.outside.iter().map(|one| one.name.as_str()).collect();
        json!({"title": self.title, "field": self.field, "id": self.id, "readers": self.audience.readers,
            "outside": outside, "unknown": self.audience.unknown})
    }
}

/// Whether the run of `ctx` may be given leave for a document it changes by a write of `class`: where the user sits at its
/// conversation, by the surface its row names ([`mode::attended`]), never for what deletes, and never in a worker's
/// conversation. A row that cannot be read gives none.
pub(super) fn may_give(ctx: &TurnContext<'_>, facade: &EntityFacade, class: Classification) -> bool {
    let Some(run) = ctx
        .run
        .filter(|_| matches!(ctx.surface, Surface::Drawer | Surface::Tui))
    else {
        return false;
    };
    class != Classification::Destructive
        && quietly(|| {
            facade
                .find(run::RUN)?
                .eq("agentRunId", Value::string(&run.run_id))
                .disable_authz()
                .one()
        })
        .unwrap_or_else(|error| {
            tracing::error!("the surface of agent run {} could not be read: {error}", run.run_id);
            None
        })
        .is_some_and(|row| mode::attended(&row))
        && quietly(|| run::model::manager_of(facade, &run.conversation_id)).is_ok_and(|manager| manager.is_none())
}

fn open(facade: &EntityFacade, conversation_id: &str, user_id: &str) -> Result<Vec<EntityValue>, Error> {
    Ok(facade
        .find(GRANT)?
        .eq("conversationId", Value::string(conversation_id))
        .eq("userId", Value::string(user_id))
        .condition(Condition::is_null("endedDate"))
        .order_by("grantedDate", false)
        .disable_authz()
        .list()?
        .values()
        .to_vec())
}

fn is_of(row: &EntityValue, ask: &DocumentAsk) -> bool {
    let is = |field: &str, value: &str| text_of(row, field).as_deref() == Some(value);
    is("screenLocation", &ask.screen_location) && is("documentField", &ask.field) && is("documentId", &ask.id)
}

/// The id of the grant that lets the call of `ctx` change the document of `ask` now, if there is one. One that cannot be
/// read is none: the user is asked.
pub(super) fn covering(
    ctx: &TurnContext<'_>,
    facade: &EntityFacade,
    ask: &DocumentAsk,
    class: Classification,
) -> Option<String> {
    let run = ctx.run?;
    if ask.audience.unknown || !may_give(ctx, facade, class) {
        return None;
    }
    let found = quietly(|| open(facade, &run.conversation_id, &ctx.user.user_id)).unwrap_or_else(|error| {
        tracing::error!(
            "the document grants of conversation {} could not be read: {error}",
            run.conversation_id
        );
        Vec::new()
    });
    let row = found.iter().find(|row| is_of(row, ask))?;
    let before: Audience = text_of(row, "audienceJson").and_then(|text| serde_json::from_str(&text).ok())?;
    if !ask.audience.newly_outside(&before).is_empty() {
        return None;
    }
    text_of(row, "agentDocumentGrantId")
}

/// The user approved the write of `view`: the agent may change its document in `conversation_id` from here on, for those
/// who saw it when the card was shown. In the transaction in place. Nothing for a write that asks for no such leave, or
/// when who sees the document could not be told.
pub(super) fn give(facade: &EntityFacade, view: &ApprovalView, conversation_id: &str) -> Result<(), Error> {
    let Some(ask) = view
        .snapshot
        .get("document")
        .and_then(|ask| serde_json::from_value::<DocumentAsk>(ask.clone()).ok())
        .filter(|ask| !ask.audience.unknown)
    else {
        return Ok(());
    };
    let audience = serde_json::to_string(&ask.audience).map_err(|error| Error::new(error.to_string()))?;
    let (mut row, there) = match open(facade, conversation_id, &view.user_id)?
        .into_iter()
        .find(|row| is_of(row, &ask))
    {
        Some(row) => (row, true),
        None => {
            let mut row = facade.make_value(GRANT)?;
            row.set_sequenced_id_primary(facade)?;
            (row, false)
        }
    };
    for (field, value) in [
        ("conversationId", conversation_id),
        ("userId", &view.user_id),
        ("screenLocation", &ask.screen_location),
        ("documentField", &ask.field),
        ("documentId", &ask.id),
        ("documentTitle", &ask.title),
        ("audienceJson", &audience),
        ("agentApprovalId", &view.approval_id),
    ] {
        row.set(field, Value::string(value));
    }
    row.set("grantedDate", run::stamp(run::now_millis()));
    if there {
        row.update(facade)
    } else {
        row.create(facade)
    }
}

/// End the grants of `conversation_id` that `user_id` gave: the one `grant_id`, or all of them. In the transaction in
/// place. Answers how many ended.
///
/// # Errors
///
/// Returns an error when the rows cannot be written.
pub(crate) fn end(
    facade: &EntityFacade,
    conversation_id: &str,
    user_id: &str,
    grant_id: Option<&str>,
) -> Result<usize, Error> {
    let _lifted = fence::lift();
    let mut ended = 0;
    for mut row in open(facade, conversation_id, user_id)? {
        if grant_id.is_some_and(|id| text_of(&row, "agentDocumentGrantId").as_deref() != Some(id)) {
            continue;
        }
        row.set("endedDate", run::stamp(run::now_millis()));
        row.update(facade)?;
        ended += 1;
    }
    Ok(ended)
}

/// The grants in force in a conversation, as its user sees them: `{grantId, title, field, id, grantedDate}`.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub(crate) fn listed(facade: &EntityFacade, conversation_id: &str, user_id: &str) -> Result<Vec<Json>, Error> {
    Ok(open(facade, conversation_id, user_id)?
        .iter()
        .map(|row| {
            json!({"grantId": text_of(row, "agentDocumentGrantId"), "title": text_of(row, "documentTitle"),
                "field": text_of(row, "documentField"), "id": text_of(row, "documentId"),
                "grantedDate": row.get("grantedDate").and_then(millis_of)})
        })
        .collect())
}
