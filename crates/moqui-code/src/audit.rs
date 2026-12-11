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

//! The application audit chain (plans 07-State-Audit section 6, 16-Operations-Rollouts section 1.3 step 5). Each
//! `AgentAuditEvent` row stores the hash of the row before it in its stream (`prevHash`) and its own hash
//! (`eventHash`). The hash is SHA-256, as lowercase hex, of the canonical JSON of
//! `{schemaVersion, streamId, auditSeq, eventType, payload, eventDate, prevHash}`. The first `prevHash` is 64 zeros.
//!
//! - [`append`] writes in the caller's transaction, so the audit row commits or rolls back with the change it
//!   records. It locks the `AgentAuditStream` head row, so appends to one stream are serial across nodes.
//! - [`stream_lock`] is the process lock for a store without row locks (the test facade). Take it before the
//!   transaction and hold it until the transaction ends. Never take it twice in one call path.
//! - [`verify`] returns the first sequence whose hash or link does not match.
//!
//! A payload holds IDs, actors, reasons and generations only. It never holds grant values, tokens or keys.

use std::sync::{Mutex, MutexGuard};

use moqui_core::entity::EntityFacade;
use moqui_core::transaction::TransactionAttribute;
use moqui_lib::error::Error;
use moqui_lib::json::{canonical_sha256, FIRST_EVENT_HASH};
use moqui_lib::object::Value;

use crate::support::{int_of, json_of, json_text, millis_of, stamp, text_of};

pub(crate) const STREAM: &str = "moqui.agent.code.AgentAuditStream";
pub(crate) const EVENT: &str = "moqui.agent.code.AgentAuditEvent";

/// The stream of operations changes: kill switches and freezes.
pub const OPS: &str = "ops";

static LOCK: Mutex<()> = Mutex::new(());

/// The process lock for appends. See the module text.
pub fn stream_lock() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The hash of one audit event.
#[must_use]
pub fn event_hash(
    stream: &str,
    seq: i64,
    event_type: &str,
    payload: &serde_json::Value,
    date_millis: i64,
    prev: &str,
) -> String {
    let date = jiff::Timestamp::from_millisecond(date_millis)
        .map(|t| t.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
        .unwrap_or_default();
    canonical_sha256(&serde_json::json!({
        "schemaVersion": 1,
        "streamId": stream,
        "auditSeq": seq,
        "eventType": event_type,
        "payload": payload,
        "eventDate": date,
        "prevHash": prev,
    }))
}

/// Ensure the head row for `stream` exists (at `lastSeq = 0`) in a separate transaction so a subsequent
/// `SELECT ... FOR UPDATE` in the caller's transaction always locks a real row on PostgreSQL instead of racing into
/// a primary-key conflict on first append.
pub(crate) fn ensure_head(facade: &EntityFacade, stream: &str) -> Result<(), Error> {
    if facade
        .find(STREAM)?
        .eq("streamId", Value::string(stream))
        .disable_authz()
        .one()?
        .is_some()
    {
        return Ok(());
    }
    let tx = facade.transactions_for(STREAM)?;
    let _ = tx.run(TransactionAttribute::ForceNew, None, || {
        let mut head = facade.make_value(STREAM)?;
        head.set("streamId", Value::string(stream));
        head.set("lastSeq", Value::I64(0));
        head.set("lastHash", Value::string(FIRST_EVENT_HASH));
        head.create(facade)
    });
    Ok(())
}

/// Lock the head row for `stream` in the caller's open transaction, creating it in a `ForceNew` transaction first if
/// missing. Callers that serialize mutations alongside an audit append lock this row first so lock order stays fixed.
pub(crate) fn lock_stream(facade: &EntityFacade, stream: &str) -> Result<moqui_core::entity::EntityValue, Error> {
    if let Some(row) = facade
        .find(STREAM)?
        .eq("streamId", Value::string(stream))
        .for_update(true)
        .disable_authz()
        .one()?
    {
        return Ok(row);
    }
    ensure_head(facade, stream)?;
    facade
        .find(STREAM)?
        .eq("streamId", Value::string(stream))
        .for_update(true)
        .disable_authz()
        .one()?
        .ok_or_else(|| Error::new(format!("audit stream head {stream} was not created")))
}

/// Append one event to `stream` in the caller's transaction. Returns its sequence.
///
/// # Errors
///
/// A database error, or no transaction (the head row lock needs one).
pub fn append(
    facade: &EntityFacade,
    stream: &str,
    event_type: &str,
    payload: &serde_json::Value,
    now: i64,
) -> Result<i64, Error> {
    let mut head = lock_stream(facade, stream)?;
    let seq = int_of(&head, "lastSeq").unwrap_or(0) + 1;
    let prev = text_of(&head, "lastHash").unwrap_or_else(|| FIRST_EVENT_HASH.to_owned());
    let text = json_text(payload);
    // hash what a reader gets back from the stored text
    let stored: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|_| payload.clone());
    let hash = event_hash(stream, seq, event_type, &stored, now, &prev);
    let mut row = facade.make_value(EVENT)?;
    row.set("streamId", Value::string(stream));
    row.set("auditSeq", Value::I64(seq));
    row.set("eventType", Value::string(event_type));
    row.set("payloadJson", Value::string(text));
    row.set("eventDate", stamp(now));
    row.set("prevHash", Value::string(prev));
    row.set("eventHash", Value::string(&hash));
    row.create(facade)?;
    head.set("lastSeq", Value::I64(seq));
    head.set("lastHash", Value::string(hash));
    head.update(facade)?;
    Ok(seq)
}

/// One stored audit event.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub seq: i64,
    pub event_type: String,
    pub payload: serde_json::Value,
    pub date: i64,
}

/// The events of `stream` in sequence order.
///
/// # Errors
///
/// A database error.
pub fn events(facade: &EntityFacade, stream: &str) -> Result<Vec<Event>, Error> {
    Ok(facade
        .find(EVENT)?
        .eq("streamId", Value::string(stream))
        .order_by("auditSeq", false)
        .disable_authz()
        .list()?
        .iter()
        .map(|row| Event {
            seq: int_of(row, "auditSeq").unwrap_or(0),
            event_type: text_of(row, "eventType").unwrap_or_default(),
            payload: json_of(row, "payloadJson"),
            date: millis_of(row, "eventDate").unwrap_or(0),
        })
        .collect())
}

/// Check the chain of `stream`: the first sequence whose hash, link or position does not match, or `None` when it
/// verifies. A head that does not match the last row also fails, at the head's sequence.
///
/// # Errors
///
/// A database error.
pub fn verify(facade: &EntityFacade, stream: &str) -> Result<Option<i64>, Error> {
    let rows = facade
        .find(EVENT)?
        .eq("streamId", Value::string(stream))
        .order_by("auditSeq", false)
        .disable_authz()
        .list()?;
    let mut prev = FIRST_EVENT_HASH.to_owned();
    let mut expected = 1;
    for row in rows.iter() {
        let seq = int_of(row, "auditSeq").unwrap_or(0);
        let stored_prev = text_of(row, "prevHash").unwrap_or_default();
        let hash = event_hash(
            stream,
            seq,
            &text_of(row, "eventType").unwrap_or_default(),
            &json_of(row, "payloadJson"),
            millis_of(row, "eventDate").unwrap_or(0),
            &stored_prev,
        );
        if seq != expected || stored_prev != prev || text_of(row, "eventHash").as_deref() != Some(hash.as_str()) {
            return Ok(Some(seq));
        }
        prev = hash;
        expected += 1;
    }
    let head = facade
        .find(STREAM)?
        .eq("streamId", Value::string(stream))
        .disable_authz()
        .one()?;
    let last = expected - 1;
    match head {
        None if last == 0 => Ok(None),
        None => Ok(Some(last)),
        Some(head) => {
            let head_seq = int_of(&head, "lastSeq").unwrap_or(0);
            if head_seq != last || (last > 0 && text_of(&head, "lastHash").as_deref() != Some(prev.as_str())) {
                Ok(Some(head_seq.max(last)))
            } else {
                Ok(None)
            }
        }
    }
}
