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
//! What follows a denial of Auto-approve: the stops that put a conversation back in Manual, and **Allow once**, the user's
//! own approval of exactly the call that was denied. An Allow once is an approval row of its own (`allowsApprovalId`
//! names the denied one, which stays as it is) with the same hash and no tool call yet. The next call of the same
//! conversation with that hash takes it ([`claim`]), once, whatever the mode is by then; nothing else fits it.

use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::Value as Json;

use super::judge::Decision;
use crate::approval::mode::{self, Mode};
use crate::approval::{
    new_id, suspended, ApprovalStatus, ApprovalView, Channel, DecideError, Decider, Grant, APPROVAL,
};
use crate::run::context::TurnContext;
use crate::run::{self, held, in_tx, quietly, Hold, CONVERSATION, RUN, TOOL_CALL};
use crate::{millis_of, text_of};

/// Why a conversation was put back in Manual: how many denials, and whether they came one after another.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stop {
    pub denials: u32,
    pub in_row: bool,
    /// The conversation put back: the manager's for a worker's denial.
    pub counted: String,
}

/// The conversation whose denials those of `conversation_id` are counted with: its manager's for a worker's, else itself.
fn counted_in(facade: &EntityFacade, conversation_id: &str) -> Result<String, Error> {
    let manager = match run::model::manager_of(facade, conversation_id)? {
        Some(run_id) => run::load_run(facade, &run_id)?,
        None => None,
    };
    Ok(manager.map_or_else(|| conversation_id.to_string(), |run| run.conversation_id))
}

fn runs_where(facade: &EntityFacade, field: &str, ids: Vec<Value>) -> Result<Vec<Value>, Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(facade
        .find(RUN)?
        .condition(Condition::is_in(field, ids))
        .disable_authz()
        .list()?
        .values()
        .iter()
        .filter_map(|row| text_of(row, "agentRunId"))
        .map(Value::string)
        .collect())
}

/// The rows of the conversation and of its workers' the classifier judged, newest first: a rule in code (a key that only
/// moves, an act that always asks) is no answer of it, and breaks no row of denials.
fn judged(facade: &EntityFacade, conversation_id: &str) -> Result<Vec<EntityValue>, Error> {
    let mut runs = runs_where(facade, "conversationId", vec![Value::string(conversation_id)])?;
    // by the conversations its runs made, so a user's own turn in a worker's counts too
    let made: Vec<Value> = if runs.is_empty() {
        Vec::new()
    } else {
        facade
            .find(CONVERSATION)?
            .condition(Condition::is_in("parentRunId", runs.clone()))
            .disable_authz()
            .list()?
            .values()
            .iter()
            .filter_map(|row| text_of(row, "conversationId"))
            .map(Value::string)
            .collect()
    };
    runs.extend(runs_where(facade, "conversationId", made)?);
    Ok(facade
        .find(APPROVAL)?
        .condition(Condition::is_in("agentRunId", runs))
        .condition(Condition::is_not_null("verdictModelId"))
        .order_by("requestedDate", true)
        .disable_authz()
        .list()?
        .values()
        .to_vec())
}

/// After a denial whose row is written, in its transaction: the conversation goes back to Manual when that was the last
/// it may have, in a row or in all, counted from the time it last was put back. A manager's conversation and its workers'
/// have one count, and the stop of any of them is the manager's, whose workers are never in a wider mode than it
/// ([`mode::of_run`]).
pub(crate) fn after_denial(
    facade: &EntityFacade,
    conversation_id: &str,
    in_row_most: u32,
    most: u32,
) -> Result<Option<Stop>, Error> {
    let denied = |row: &EntityValue| text_of(row, "verdict").as_deref() == Some(Decision::Deny.as_str());
    // a denial's own result says it ended the mode; what a write that ran answered is anyone's text
    let stopped = |row: &EntityValue| {
        denied(row)
            && text_of(row, "resultJson")
                .and_then(|result| serde_json::from_str::<Json>(&result).ok())
                .is_some_and(|result| result[STOPPED].is_u64())
    };
    let counted = counted_in(facade, conversation_id)?;
    // held to the end of the transaction, so of two denials at once the later sees the first
    facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(&counted))
        .for_update(true)
        .disable_authz()
        .one()?;
    let rows = judged(facade, &counted)?;
    let since: Vec<&EntityValue> = rows.iter().take_while(|row| !stopped(row)).collect();
    let count = |many: usize| u32::try_from(many).unwrap_or(u32::MAX);
    let in_row = count(since.iter().take_while(|row| denied(row)).count());
    let all = count(since.iter().filter(|row| denied(row)).count());
    let stop = if in_row_most > 0 && in_row >= in_row_most {
        Stop {
            denials: in_row,
            in_row: true,
            ..Stop::default()
        }
    } else if most > 0 && all >= most {
        Stop {
            denials: all,
            in_row: false,
            ..Stop::default()
        }
    } else {
        return Ok(None);
    };
    mode::choose(facade, &counted, Mode::Manual)?;
    if counted != conversation_id {
        mode::choose(facade, conversation_id, Mode::Manual)?;
    }
    Ok(Some(Stop { counted, ..stop }))
}

/// In the result of the denial that ended the mode: after how many.
pub(crate) const STOPPED: &str = "stopped";

/// Let the denied call `approval_id` through once, as `decider`, who is its user: the id of the approval made for it. One
/// that is there and not taken yet is given again, so a second click makes no second one.
///
/// # Errors
///
/// [`DecideError::NotFound`] for another user's approval or none, [`DecideError::Refused`] for one that Auto-approve did
/// not deny, and one allowed and used already.
pub fn allow_once(
    factory: &Arc<ExecutionContextFactory>,
    approval_id: &str,
    decider: &Decider,
) -> Result<String, DecideError> {
    let facade = run::facade_of(factory)?;
    let minutes = crate::facade(factory).conf().limits.approval_ttl_minutes.max(1);
    let id = new_id()?;
    suspended(&facade, || {
        quietly(|| {
            let made = in_tx(&facade, || {
                let Some(denied) = facade
                    .find(APPROVAL)?
                    .eq("agentApprovalId", Value::string(approval_id))
                    .eq("userId", Value::string(decider.user_id()))
                    .for_update(true)
                    .disable_authz()
                    .one()?
                else {
                    return Ok(Err(DecideError::NotFound));
                };
                let view = ApprovalView::of(&denied);
                if view.status != ApprovalStatus::Rejected
                    || view.decision_channel.as_deref() != Some(Channel::Auto.as_str())
                {
                    return Ok(Err(DecideError::Refused(
                        "only a call that Auto-approve denied is allowed once".to_string(),
                    )));
                }
                let earlier = facade
                    .find(APPROVAL)?
                    .eq("allowsApprovalId", Value::string(approval_id))
                    .disable_authz()
                    .list()?;
                let now = run::now_millis();
                for row in earlier.values() {
                    let open = ApprovalView::of(row);
                    if is_open(&open, now) {
                        return Ok(Ok(open.approval_id));
                    }
                }
                if !earlier.values().is_empty() {
                    return Ok(Err(DecideError::Refused(
                        "this call was allowed once already; ask the agent to make it again if it is still wanted"
                            .to_string(),
                    )));
                }
                // allowing it is approving it
                if let Err(why) = decider.confirm(&view) {
                    return Ok(Err(why));
                }
                let mut row = facade.make_value(APPROVAL)?;
                for field in [
                    "agentRunId",
                    "userId",
                    "agentId",
                    "classificationEnumId",
                    "targetKind",
                    "targetName",
                    "argumentsJson",
                    "argumentsHash",
                    "snapshotJson",
                    "recordRefsJson",
                ] {
                    if let Some(value) = denied.get(field) {
                        row.set(field, value.clone());
                    }
                }
                row.set("agentApprovalId", Value::string(&id));
                row.set("allowsApprovalId", Value::string(approval_id));
                row.set("statusId", Value::string(ApprovalStatus::Approved.status_id()));
                row.set("decidedByUserId", Value::string(decider.user_id()));
                row.set("decisionDate", run::stamp(now));
                row.set("decisionChannel", Value::string(decider.channel().as_str()));
                row.set("requestedDate", run::stamp(now));
                row.set("expireDate", run::stamp(now + i64::from(minutes) * 60_000));
                row.create(&facade)?;
                Ok(Ok(id.clone()))
            });
            made.map_err(DecideError::from)?
        })
    })
}

/// Whether an Allow once waits for its call.
fn is_open(view: &ApprovalView, now: i64) -> bool {
    view.status == ApprovalStatus::Approved
        && view.tool_call_id.is_empty()
        && view.expires.is_some_and(|expires| expires > now)
}

/// The Allow once for the call of `ctx`, whose hash is `hash`, taken for it: no other call gets it.
///
/// # Errors
///
/// Returns an error when the rows cannot be read or written, or the run is another node's.
pub(crate) fn claim(ctx: &TurnContext<'_>, facade: &EntityFacade, hash: &str) -> Result<Option<Grant>, Error> {
    let Some(run) = ctx.run else {
        return Ok(None);
    };
    let open = |facade: &EntityFacade| -> Result<Vec<EntityValue>, Error> {
        Ok(facade
            .find(APPROVAL)?
            .eq("userId", Value::string(&ctx.user.user_id))
            .eq("statusId", Value::string(ApprovalStatus::Approved.status_id()))
            .eq("argumentsHash", Value::string(hash))
            .condition(Condition::is_not_null("allowsApprovalId"))
            .condition(Condition::is_null("toolCallId"))
            .disable_authz()
            .list()?
            .values()
            .to_vec())
    };
    let _lifted = moqui_core::entity::fence::lift();
    quietly(|| {
        // one read for most writes
        if open(facade)?.is_empty() {
            return Ok(None);
        }
        in_tx(facade, || {
            held(facade, &run.run_id, ctx.events.holder(), Hold::Lease)?;
            let now = run::now_millis();
            for found in open(facade)? {
                let view = ApprovalView::of(&found);
                let of_here =
                    run::load_run(facade, &view.run_id)?.is_some_and(|its| its.conversation_id == run.conversation_id);
                if !of_here || found.get("expireDate").and_then(millis_of).is_none_or(|at| at <= now) {
                    continue;
                }
                let taken = facade
                    .find(APPROVAL)?
                    .eq("agentApprovalId", Value::string(&view.approval_id))
                    .condition(Condition::is_null("toolCallId"))
                    .for_update(true)
                    .disable_authz()
                    .update_all([
                        ("toolCallId".to_string(), Value::string(&ctx.call.tool_call_id)),
                        ("agentRunId".to_string(), Value::string(&run.run_id)),
                    ])?;
                if taken == 0 {
                    continue;
                }
                facade
                    .find(TOOL_CALL)?
                    .eq("toolCallId", Value::string(&ctx.call.tool_call_id))
                    .for_update(true)
                    .disable_authz()
                    .update_all([("agentApprovalId".to_string(), Value::string(&view.approval_id))])?;
                return Ok(Some(Grant {
                    approval_id: view.approval_id,
                    args_hash: hash.to_string(),
                }));
            }
            Ok(None)
        })
    })
}
