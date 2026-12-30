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

//! The `AgentRunEvent` hash chain (plans 07-State-Audit section 6). Each event stores the hash of the one before
//! (`prevHash`) and its own (`eventHash`, [`moqui_lib::json::run_event_hash`]). The caller holds the run row locked
//! and [`append_lock`], so appends are serial per run: the row lock across nodes, the stripe lock in this process
//! (a store without row locks, such as the test facade, still gets one writer per run).

use std::sync::{Mutex, MutexGuard};

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::json::{run_event_hash, FIRST_EVENT_HASH};
use moqui_lib::object::Value;

use super::RUN_EVENT;
use crate::support::{json_of, millis_of, stamp, text_of};

const STRIPES: usize = 64;
static LOCKS: [Mutex<()>; STRIPES] = [const { Mutex::new(()) }; STRIPES];

/// The process lock for appends to `run_id`'s events. Take it before the transaction that reads `lastEventSeq`
/// and hold it until that transaction ends. Never take a second one while holding one.
pub fn append_lock(run_id: &str) -> MutexGuard<'static, ()> {
    let stripe = run_id.bytes().fold(0usize, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(usize::from(byte))
    }) % STRIPES;
    LOCKS[stripe].lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Fill `row` as event `seq` of `run_id` and link it to the event before.
///
/// # Errors
///
/// A database error reading the event before.
pub fn fill(
    facade: &EntityFacade,
    row: &mut EntityValue,
    run_id: &str,
    seq: i64,
    event_type: &str,
    payload: &serde_json::Value,
    now: i64,
) -> Result<(), Error> {
    let prev = prev_hash(facade, run_id, seq)?;
    let text = crate::support::json_text(payload);
    // hash what a reader gets back from the stored text, so a float that does not round-trip still verifies
    let stored: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|_| payload.clone());
    row.set("agentRunId", Value::string(run_id));
    row.set("eventSeq", Value::I64(seq));
    row.set("eventType", Value::string(event_type));
    row.set("payloadJson", Value::string(text));
    row.set("eventDate", stamp(now));
    row.set(
        "eventHash",
        Value::string(run_event_hash(run_id, seq, event_type, &stored, now, &prev)),
    );
    row.set("prevHash", Value::string(prev));
    Ok(())
}

fn prev_hash(facade: &EntityFacade, run_id: &str, seq: i64) -> Result<String, Error> {
    if seq <= 1 {
        return Ok(FIRST_EVENT_HASH.to_string());
    }
    let before = facade
        .find(RUN_EVENT)?
        .eq("agentRunId", Value::string(run_id))
        .eq("eventSeq", Value::I64(seq - 1))
        .disable_authz()
        .one()?;
    // an event from before the chain links as a first event
    Ok(before
        .and_then(|row| text_of(&row, "eventHash"))
        .unwrap_or_else(|| FIRST_EVENT_HASH.to_string()))
}

/// Check the chain of `run_id`: the first event whose hash or link does not match, or `None` when it verifies.
///
/// # Errors
///
/// A database error.
pub fn verify(facade: &EntityFacade, run_id: &str) -> Result<Option<i64>, Error> {
    let rows = facade
        .find(RUN_EVENT)?
        .eq("agentRunId", Value::string(run_id))
        .order_by("eventSeq", false)
        .disable_authz()
        .list()?;
    let mut prev = FIRST_EVENT_HASH.to_string();
    for row in rows.iter() {
        let seq = crate::support::int_of(row, "eventSeq").unwrap_or_default();
        let stored = text_of(row, "eventHash").unwrap_or_default();
        let hash = run_event_hash(
            run_id,
            seq,
            &text_of(row, "eventType").unwrap_or_default(),
            &json_of(row, "payloadJson"),
            millis_of(row, "eventDate").unwrap_or_default(),
            &prev,
        );
        if text_of(row, "prevHash").as_deref() != Some(prev.as_str()) || stored != hash {
            return Ok(Some(seq));
        }
        prev = stored;
    }
    Ok(None)
}

#[cfg(test)]
#[path = "chain_tests.rs"]
mod tests;
