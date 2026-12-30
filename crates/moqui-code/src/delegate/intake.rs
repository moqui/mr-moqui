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

//! Turn intake (plan 33 §4 rules 4–8): the only path that turns a delivery into model input.
//!
//! Intake walks a recipient's open deliveries in channel order under the channel lock. It claims each one for one
//! turn with a stable provider operation key, so a retry of the same turn gets the same inputs and keys. A claimed
//! delivery whose provider acceptance is not known parks, and it blocks the later turn inputs of that channel until
//! [`settle`] proves it was accepted or never sent. Ask replies never enter this queue: they return through
//! [`super::channel::ask_outcome`]. A delivery for a replaced workload generation disposes as superseded. A delivery
//! whose scope check fails now becomes `restricted` and reaches the model only as a typed status.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::channel::{scope_ok, FileRef};
use super::{lock_channel, member, sha256_hex, state, CHANNEL, DELIVERY, MEMBER, MESSAGE};
use crate::support::{in_tx, int_of, json_of, stamp, text_of};

/// One turn input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Message {
        channel_id: String,
        message_id: String,
        seq: i64,
        from_run: String,
        intent: String,
        body: String,
        refs: Vec<FileRef>,
        /// The stable provider turn operation key: one per channel, message and recipient run.
        op_key: String,
    },
    /// A server-generated status in place of text the recipient may not read.
    Restricted {
        channel_id: String,
        message_id: String,
        seq: i64,
        from_run: String,
    },
}

fn op_key(channel: &str, message: &str, run: &str) -> String {
    sha256_hex(&format!("moqui.code.intake.v1\n{channel}\n{message}\n{run}"))[..32].to_string()
}

fn message_input(facade: &EntityFacade, d: &EntityValue, run: &str) -> Result<Option<Input>, Error> {
    let channel_id = text_of(d, "channelId").unwrap_or_default();
    let message_id = text_of(d, "messageId").unwrap_or_default();
    let Some(m) = facade
        .find(MESSAGE)?
        .eq("agentMessageId", Value::string(&message_id))
        .disable_authz()
        .one()?
    else {
        return Ok(None);
    };
    super::verified_message(facade, &m)?;
    Ok(Some(Input::Message {
        op_key: op_key(&channel_id, &message_id, run),
        channel_id,
        message_id,
        seq: int_of(d, "messageSeq").unwrap_or(0),
        from_run: text_of(&m, "agentRunId").unwrap_or_default(),
        intent: text_of(d, "intent").unwrap_or_default(),
        body: text_of(&m, "bodyText").unwrap_or_default(),
        refs: FileRef::from_json(&json_of(&m, "fileRefsJson")),
    }))
}

fn set_state(
    facade: &EntityFacade,
    d: &mut EntityValue,
    to: &str,
    reason: Option<&str>,
    now: i64,
) -> Result<(), Error> {
    d.set("state", Value::string(to));
    if let Some(reason) = reason {
        d.set("reason", Value::string(reason));
    }
    d.set("updatedDate", stamp(now));
    d.update(facade)
}

/// Take the turn inputs of `run` for `turn_id`. The caller passes the executor's workload generation; a stale
/// executor gets nothing.
///
/// # Errors
///
/// A database error.
pub fn intake(
    facade: &EntityFacade,
    run: &str,
    workload_gen: i64,
    turn_id: &str,
    now: i64,
) -> Result<Vec<Input>, Error> {
    let memberships = facade
        .find(MEMBER)?
        .eq("runId", Value::string(run))
        .eq("state", Value::string("active"))
        .order_by("channelId", false)
        .disable_authz()
        .list()?
        .into_values();
    let mut inputs = Vec::new();
    for m in memberships {
        let channel_id = text_of(&m, "channelId").unwrap_or_default();
        in_tx(facade, CHANNEL, || {
            let Some(channel) = lock_channel(facade, &channel_id)? else {
                return Ok(());
            };
            if text_of(&channel, "channelState").as_deref() != Some("open") {
                return Ok(());
            }
            let Some(me) = member(facade, &channel_id, run)?.filter(|m| state(m) == "active") else {
                return Ok(());
            };
            if int_of(&me, "workloadGen") != Some(workload_gen) {
                return Ok(());
            }
            let rows = facade
                .find(DELIVERY)?
                .eq("channelId", Value::string(&channel_id))
                .eq("recipientRunId", Value::string(run))
                .condition(Condition::is_in(
                    "state",
                    vec![Value::string("pending"), Value::string("claimed")],
                ))
                .condition(Condition::not_equals("intent", Value::string("reply")))
                .order_by("messageSeq", false)
                .for_update(true)
                .disable_authz()
                .list()?
                .into_values();
            for mut d in rows {
                if state(&d) == "claimed" {
                    if text_of(&d, "boundTurnId").as_deref() == Some(turn_id) {
                        inputs.extend(message_input(facade, &d, run)?);
                        continue;
                    }
                    // unproved provider acceptance: a gap that blocks the later inputs
                    break;
                }
                if int_of(&d, "recipientGen") != Some(workload_gen) {
                    set_state(facade, &mut d, "disposed", Some("superseded"), now)?;
                    continue;
                }
                let Some(input) = message_input(facade, &d, run)? else {
                    set_state(facade, &mut d, "disposed", Some("missing"), now)?;
                    continue;
                };
                let Input::Message {
                    from_run, refs, intent, ..
                } = &input
                else {
                    continue;
                };
                // the handoff is a trusted typed projection; text rechecks both sides now
                let readable = intent == "handoff"
                    || member(facade, &channel_id, from_run)?.is_some_and(|sender| scope_ok(&sender, &me, refs));
                if !readable {
                    set_state(facade, &mut d, "restricted", Some("scope"), now)?;
                    inputs.push(Input::Restricted {
                        channel_id: channel_id.clone(),
                        message_id: text_of(&d, "messageId").unwrap_or_default(),
                        seq: int_of(&d, "messageSeq").unwrap_or(0),
                        from_run: from_run.clone(),
                    });
                    continue;
                }
                let message_id = text_of(&d, "messageId").unwrap_or_default();
                d.set("boundTurnId", Value::string(turn_id));
                d.set("providerOpKey", Value::string(op_key(&channel_id, &message_id, run)));
                set_state(facade, &mut d, "claimed", None, now)?;
                inputs.push(input);
            }
            Ok(())
        })?;
    }
    Ok(inputs)
}

/// What the driver knows about the provider's acceptance of a turn's inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acceptance {
    /// Verified provider acceptance.
    Accepted,
    /// The receipt was lost: the inputs park at `claimed`.
    Unknown,
    /// Proof that the provider never took them: they go back to `pending` for a new send.
    NotSent,
}

/// Settle the claimed inputs of one turn. Returns how many rows moved.
///
/// # Errors
///
/// A database error.
pub fn settle(facade: &EntityFacade, run: &str, turn_id: &str, outcome: Acceptance, now: i64) -> Result<usize, Error> {
    if outcome == Acceptance::Unknown {
        return Ok(0);
    }
    in_tx(facade, DELIVERY, || {
        let rows = facade
            .find(DELIVERY)?
            .eq("recipientRunId", Value::string(run))
            .eq("state", Value::string("claimed"))
            .eq("boundTurnId", Value::string(turn_id))
            .for_update(true)
            .disable_authz()
            .list()?
            .into_values();
        for mut d in rows.iter().cloned() {
            if outcome == Acceptance::Accepted {
                set_state(facade, &mut d, "acknowledged", None, now)?;
            } else {
                d.set("boundTurnId", Value::Null);
                d.set("providerOpKey", Value::Null);
                set_state(facade, &mut d, "pending", None, now)?;
            }
        }
        Ok(rows.len())
    })
}

/// Commit the recipient's input cursor on a channel: acknowledged deliveries up to `seq` become `delivered`.
///
/// # Errors
///
/// A database error.
pub fn commit_cursor(facade: &EntityFacade, run: &str, channel_id: &str, seq: i64, now: i64) -> Result<(), Error> {
    in_tx(facade, CHANNEL, || {
        lock_channel(facade, channel_id)?;
        let rows = facade
            .find(DELIVERY)?
            .eq("channelId", Value::string(channel_id))
            .eq("recipientRunId", Value::string(run))
            .eq("state", Value::string("acknowledged"))
            .condition(Condition::less_equal("messageSeq", Value::I64(seq)))
            .for_update(true)
            .disable_authz()
            .list()?
            .into_values();
        for mut d in rows {
            set_state(facade, &mut d, "delivered", None, now)?;
        }
        if let Some(mut me) = member(facade, channel_id, run)? {
            if int_of(&me, "inputCursor").unwrap_or(0) < seq {
                me.set("inputCursor", Value::I64(seq));
                me.update(facade)?;
            }
        }
        Ok(())
    })
}
