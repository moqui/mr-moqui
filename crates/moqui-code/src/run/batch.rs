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

//! Runner event batch receipts (plans 07-State-Audit section 6, step 8). A runner sends its harness events as
//! numbered frames in batches. [`commit`] writes one batch through the mirror under one run lock and stores an
//! `AgentRunnerEventBatch` receipt, keyed by run, runner generation, session and first frame, with the frame range,
//! the digest and the assigned `eventSeq` range.
//!
//! Rules:
//!
//! - The runner generation is the run's `leaseGeneration` (0 when unset). Another generation is refused.
//! - The same key and digest again returns the prior acknowledgment and writes nothing.
//! - The same key with another digest is a conflict.
//! - A batch must start at the cursor: one past the last committed frame of that run, generation and session.
//!   Otherwise the caller gets the cursor and retries from it with the same frame identity.
//! - When the runner cannot supply the missing frames, [`record_gap`] stores a `stream.gap` event and a gap
//!   receipt, so the cursor moves on. Missing history is never filled with made-up output.
//! - A text delta takes a frame number and is live only, as in the mirror.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::json::canonical_sha256;
use moqui_lib::object::Value;
use serde_json::json;

use super::mirror::{self, RunTarget};
use super::{RUN, RUN_EVENT};
use crate::driver::HarnessEvent;
use crate::shell::CONVERSATION;
use crate::support::{in_tx, int_of, now_millis, stamp, text_of};

pub(crate) const BATCH: &str = "moqui.agent.code.AgentRunnerEventBatch";

/// The first frame number of a session.
pub const FIRST_FRAME: i64 = 1;

const KIND_FRAMES: &str = "frames";
const KIND_GAP: &str = "gap";

/// One batch from a runner.
#[derive(Debug, Clone, Copy)]
pub struct Batch<'a> {
    pub runner_generation: i64,
    pub first_frame: i64,
    pub frames: &'a [HarnessEvent],
}

/// The acknowledgment of a committed batch.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ack {
    pub first_frame: i64,
    pub last_frame: i64,
    pub digest: String,
    /// The `eventSeq` range the batch was given; `None` when every frame was live only.
    pub first_seq: Option<i64>,
    pub last_seq: Option<i64>,
    /// The live events to publish (deltas). Empty on a replay.
    pub live: Vec<serde_json::Value>,
    /// The run passed a cap: the caller interrupts the turn.
    pub interrupt: bool,
}

/// What [`commit`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Committed(Ack),
    /// The batch was committed before; this is the prior acknowledgment.
    Replayed(Ack),
    /// The batch does not start at the cursor. Retry from `cursor`.
    Mismatch {
        cursor: i64,
    },
    /// The same frames were committed with another digest.
    Conflict {
        cursor: i64,
    },
    /// The runner generation is not the run's.
    StaleGeneration {
        current: i64,
    },
}

fn frame_json(event: &HarnessEvent) -> serde_json::Value {
    match event {
        HarnessEvent::SessionState { state, model } => json!({"t": "session", "state": state, "model": model}),
        HarnessEvent::ThreadState { native_ref } => json!({"t": "thread", "ref": native_ref}),
        HarnessEvent::MessageDelta { item_ref, text } => json!({"t": "delta", "item": item_ref, "text": text}),
        HarnessEvent::MessageDone { item_ref, text } => json!({"t": "message", "item": item_ref, "text": text}),
        HarnessEvent::ReasoningDone { item_ref, text } => json!({"t": "reasoning", "item": item_ref, "text": text}),
        HarnessEvent::ToolCall { item_ref, name, input } => {
            json!({"t": "tool.call", "item": item_ref, "name": name, "input": input})
        }
        HarnessEvent::ToolResult {
            item_ref,
            output,
            is_error,
        } => json!({"t": "tool.result", "item": item_ref, "output": output, "error": is_error}),
        HarnessEvent::Approval {
            request_ref,
            tool,
            input,
        } => json!({"t": "approval", "request": request_ref, "tool": tool, "input": input}),
        HarnessEvent::Usage {
            input_tokens,
            output_tokens,
            cost_usd,
        } => json!({"t": "usage", "in": input_tokens, "out": output_tokens, "cost": cost_usd}),
        HarnessEvent::TurnDone { reason, detail } => {
            json!({"t": "turn.done", "reason": format!("{reason:?}"), "detail": detail})
        }
        HarnessEvent::Protocol { message } => json!({"t": "protocol", "message": message}),
        HarnessEvent::Exited { code } => json!({"t": "exited", "code": code}),
    }
}

/// The digest of a batch: SHA-256 of the canonical JSON of its first frame and frames.
#[must_use]
pub fn digest(first_frame: i64, frames: &[HarnessEvent]) -> String {
    let frames: Vec<_> = frames.iter().map(frame_json).collect();
    canonical_sha256(&json!({"firstFrame": first_frame, "frames": frames}))
}

fn receipts(facade: &EntityFacade, target: &RunTarget, generation: i64) -> Result<Vec<EntityValue>, Error> {
    Ok(facade
        .find(BATCH)?
        .eq("runId", Value::string(&target.run_id))
        .eq("runnerGeneration", Value::I64(generation))
        .eq("sessionId", Value::string(&target.harness_session_id))
        .disable_authz()
        .list()?
        .iter()
        .cloned()
        .collect())
}

fn cursor_of(rows: &[EntityValue]) -> i64 {
    rows.iter()
        .filter_map(|row| int_of(row, "lastFrameId"))
        .max()
        .map_or(FIRST_FRAME, |last| last + 1)
}

fn ack_of(row: &EntityValue) -> Ack {
    Ack {
        first_frame: int_of(row, "firstFrameId").unwrap_or(0),
        last_frame: int_of(row, "lastFrameId").unwrap_or(0),
        digest: text_of(row, "digest").unwrap_or_default(),
        first_seq: int_of(row, "firstEventSeq"),
        last_seq: int_of(row, "lastEventSeq"),
        live: Vec::new(),
        interrupt: false,
    }
}

/// Lock the thread and then the run, the order of the commands. Returns the run's generation.
fn lock_run(facade: &EntityFacade, target: &RunTarget) -> Result<i64, Error> {
    facade
        .find(CONVERSATION)?
        .eq("conversationId", Value::string(&target.conversation_id))
        .for_update(true)
        .disable_authz()
        .one()?;
    let run = facade
        .find(RUN)?
        .eq("agentRunId", Value::string(&target.run_id))
        .for_update(true)
        .disable_authz()
        .one()?
        .ok_or_else(|| Error::new(format!("there is no agent run {}", target.run_id)))?;
    Ok(int_of(&run, "leaseGeneration").unwrap_or(0))
}

#[allow(clippy::too_many_arguments)]
fn put_receipt(
    facade: &EntityFacade,
    target: &RunTarget,
    generation: i64,
    first: i64,
    last: i64,
    digest: &str,
    seqs: (Option<i64>, Option<i64>),
    kind: &str,
    now: i64,
) -> Result<(), Error> {
    let mut row = facade.make_value(BATCH)?;
    row.set("runId", Value::string(&target.run_id));
    row.set("runnerGeneration", Value::I64(generation));
    row.set("sessionId", Value::string(&target.harness_session_id));
    row.set("firstFrameId", Value::I64(first));
    row.set("lastFrameId", Value::I64(last));
    row.set("frameCount", Value::I64(last - first + 1));
    row.set("digest", Value::string(digest));
    row.set("firstEventSeq", seqs.0.map_or(Value::Null, Value::I64));
    row.set("lastEventSeq", seqs.1.map_or(Value::Null, Value::I64));
    row.set("kindEnumId", Value::string(kind));
    row.set("createdDate", stamp(now));
    row.create(facade)
}

/// Commit one batch for `target`. An empty batch gets the cursor.
///
/// # Errors
///
/// When the run is missing or a write fails. A failed write rolls back the whole batch.
pub fn commit(facade: &EntityFacade, target: &RunTarget, batch: &Batch<'_>) -> Result<Outcome, Error> {
    let _append = super::chain::append_lock(&target.run_id);
    in_tx(facade, RUN, || {
        let current = lock_run(facade, target)?;
        if batch.runner_generation != current {
            return Ok(Outcome::StaleGeneration { current });
        }
        let rows = receipts(facade, target, current)?;
        let cursor = cursor_of(&rows);
        let digest = digest(batch.first_frame, batch.frames);
        let count = i64::try_from(batch.frames.len()).unwrap_or(i64::MAX);
        if let Some(prior) = rows
            .iter()
            .find(|row| int_of(row, "firstFrameId") == Some(batch.first_frame))
        {
            let same = text_of(prior, "digest").as_deref() == Some(digest.as_str())
                && int_of(prior, "frameCount") == Some(count);
            return Ok(if same {
                Outcome::Replayed(ack_of(prior))
            } else {
                Outcome::Conflict { cursor }
            });
        }
        if batch.frames.is_empty() || batch.first_frame != cursor {
            return Ok(Outcome::Mismatch { cursor });
        }
        let mut ack = Ack {
            first_frame: batch.first_frame,
            last_frame: batch.first_frame + count - 1,
            digest,
            ..Ack::default()
        };
        for event in batch.frames {
            let applied = if matches!(event, HarnessEvent::MessageDelta { .. }) {
                mirror::apply(facade, target, event)?
            } else {
                mirror::apply_in_tx(facade, target, event)?
            };
            ack.live.extend(applied.live);
            ack.interrupt |= applied.interrupt;
            if let Some(seq) = applied.event_seq {
                ack.first_seq.get_or_insert(seq);
                ack.last_seq = Some(seq);
            }
        }
        put_receipt(
            facade,
            target,
            current,
            ack.first_frame,
            ack.last_frame,
            &ack.digest,
            (ack.first_seq, ack.last_seq),
            KIND_FRAMES,
            now_millis(),
        )?;
        Ok(Outcome::Committed(ack))
    })
}

/// Record that the runner cannot supply frames `cursor..=last_frame`: a `stream.gap` run event and a gap receipt.
/// Returns the event's `eventSeq`, or `Err(cursor)` when the range does not start at the cursor or is empty, or the
/// generation is stale.
///
/// # Errors
///
/// When the run is missing or a write fails.
pub fn record_gap(
    facade: &EntityFacade,
    target: &RunTarget,
    runner_generation: i64,
    first_frame: i64,
    last_frame: i64,
) -> Result<Result<i64, i64>, Error> {
    let _append = super::chain::append_lock(&target.run_id);
    in_tx(facade, RUN, || {
        let current = lock_run(facade, target)?;
        let cursor = cursor_of(&receipts(facade, target, current)?);
        if runner_generation != current || first_frame != cursor || last_frame < first_frame {
            return Ok(Err(cursor));
        }
        let now = now_millis();
        let mut run = facade
            .find(RUN)?
            .eq("agentRunId", Value::string(&target.run_id))
            .disable_authz()
            .one()?
            .ok_or_else(|| Error::new(format!("there is no agent run {}", target.run_id)))?;
        let seq = int_of(&run, "lastEventSeq").unwrap_or(0) + 1;
        run.set("lastEventSeq", Value::I64(seq));
        run.update(facade)?;
        let payload = json!({
            "sessionId": target.harness_session_id,
            "runnerGeneration": current,
            "firstFrame": first_frame,
            "lastFrame": last_frame,
        });
        let mut event = facade.make_value(RUN_EVENT)?;
        super::chain::fill(facade, &mut event, &target.run_id, seq, "stream.gap", &payload, now)?;
        event.create(facade)?;
        put_receipt(
            facade,
            target,
            current,
            first_frame,
            last_frame,
            KIND_GAP,
            (Some(seq), Some(seq)),
            KIND_GAP,
            now,
        )?;
        Ok(Ok(seq))
    })
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;
