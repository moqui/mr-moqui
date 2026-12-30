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

//! The optional host connection to Assist. The provider identifies the configured agent,
//! never a client-supplied endpoint, credential, execution user or model binding.

use std::sync::Arc;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use serde_json::json;

use crate::support::{current_user, has_permission, text_of};

/// The model slug on the wire selects this agent. Assist resolves its own model.
pub const AGENT: &str = "assist";

/// A checked message for a locked conversation.
pub struct Turn<'a> {
    pub user: &'a str,
    pub thread: &'a str,
    pub request: &'a str,
    pub message: &'a str,
    pub text: &'a str,
}

/// The host installs this on factories with both features. A start returns the run id and status id.
pub struct Engine {
    pub ready: fn(&ExecutionContextFactory, &EntityFacade) -> bool,
    pub start: Start,
    pub cancel: fn(&Arc<ExecutionContextFactory>, &str, &str) -> Result<(), Error>,
}

pub type Start = fn(&Arc<ExecutionContextFactory>, &Turn<'_>) -> Result<(String, &'static str), Error>;

fn engine() -> Option<(Arc<ExecutionContextFactory>, Arc<Engine>)> {
    let factory =
        ExecutionContext::with_current(|ec| ec.agent_origin().is_none().then(|| Arc::clone(ec.factory()))).flatten()?;
    let adapter = factory.extension_if_present::<Engine>()?;
    Some((factory, adapter))
}

pub(crate) fn is_assist(thread: &EntityValue) -> bool {
    text_of(thread, "engineEnumId").as_deref() == Some("AgengNative")
        && text_of(thread, "agentId").as_deref() == Some(AGENT)
}

fn permitted(user: &str) -> bool {
    current_user().as_deref() == Some(user)
        && has_permission(crate::USE_PERMISSION)
        && has_permission("AgentUse")
        && !moqui_core::user::is_external_user(user)
}

pub(crate) fn available(facade: &EntityFacade, user: &str) -> bool {
    permitted(user) && engine().is_some_and(|(factory, adapter)| (adapter.ready)(&factory, facade))
}

// The cancellation flag is durable. Wake this node's worker only after the receipt commits.
// A remote worker sees the same flag on renewal. Cancellation works even if the model went offline.
pub(crate) fn notify_cancel(facade: &EntityFacade, user: &str, run_id: &str) -> Result<(), Error> {
    let (factory, adapter) = engine()
        .filter(|_| permitted(user))
        .ok_or_else(|| Error::new("Assist is unavailable"))?;
    let tx = facade.transactions_for(crate::command::COMMAND)?;
    if !tx.in_transaction() || !tx.shares_stack(&facade.transactions_for(crate::run::RUN)?) {
        return Err(Error::new("native cancellation must join the command transaction"));
    }
    let user = user.to_owned();
    let id = run_id.to_owned();
    tx.on_commit(move || {
        if let Err(error) = (adapter.cancel)(&factory, &id, &user) {
            tracing::error!("could not notify the worker of the cancellation of run {id}: {error}");
        }
    })
}

pub(crate) fn start(facade: &EntityFacade, turn: &Turn<'_>) -> Result<(String, &'static str), Error> {
    let refused = || Error::new("native Assist is unavailable");
    let _authz = ExecutionContext::with_current(ExecutionContext::require_authz);
    if !available(facade, turn.user) {
        return Err(refused());
    }
    let (factory, adapter) = engine().ok_or_else(refused)?;
    let tx = facade.transactions_for(crate::command::COMMAND)?;
    let actual = factory.entity().ok_or_else(refused)?;
    if !tx.in_transaction() || !tx.shares_stack(&actual.transactions_for(crate::run::RUN)?) {
        return Err(Error::new("native start must join the command transaction"));
    }
    for entity in [
        crate::shell::CONVERSATION,
        crate::run::MESSAGE,
        crate::run::PART,
        crate::run::RUN_EVENT,
        crate::change::CHANGE,
    ] {
        if !tx.shares_stack(&facade.transactions_for(entity)?) {
            return Err(Error::new("native start requires one transaction group"));
        }
    }
    (adapter.start)(&factory, turn)
}

/// Write the user's change cursor with the native event batch. No message content goes in this feed.
///
/// # Errors
/// An incomplete run or failed change insert aborts the event write.
pub fn project(facade: &EntityFacade, run: &EntityValue) -> Result<(), Error> {
    let field = |key| text_of(run, key).ok_or_else(|| Error::new("incomplete native run"));
    let thread = field("conversationId")?;
    let id = field("agentRunId")?;
    let status = field("statusId")?;
    crate::change::append(
        facade,
        &crate::change::ChangeSpec {
            change_type: "run.updated".into(),
            conversation_id: Some(thread.clone()),
            project_id: None,
            user_id: Some(field("userId")?),
            payload: json!({"runId":id,"threadId":thread,"status":status}),
        },
    )?;
    Ok(())
}
