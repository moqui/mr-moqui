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

//! The files of inbound messages whose sender names their addresses (an item's `filesLater`: another XMPP server's):
//! fetched after the batch is stored and answered, on at most [`WORKERS`] threads of their own a node, so neither a
//! request worker nor the message's transaction waits on a file's host.
//!
//! - `check#BridgeFiles`: what `process#Inbound` does with such an item: `later` (it waits for its files), `now` (this
//!   process runs no bridge worker: a test, a command line) or `none` (as many as may wait do, [`WAITING_SOURCE`] of
//!   one source or [`WAITING_ALL`]: the message is posted at once, its files named as not received).
//! - `wake#BridgeFiles` starts the threads for the batches that wait: `ChatBridgeInbound.filesDate` is when a batch's
//!   files may be fetched, `filesSource` whose they are. A batch is claimed by moving `filesDate` on by a lease
//!   ([`FILES_LEASE_MILLIS`]), so one node works it and another takes it over after a stop; one of a source at a time on
//!   a node, so a slow host holds up its own source's files only. The bridge worker looks each round for any left.
//! - The work is `process#Inbound` with `fetchFiles`, which bounds the files' time and bytes for a message and a batch.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

use moqui_db::sql::Condition;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use super::{current_factory, force_new, now_millis, param, text_of};
use crate::context::ExecutionContextFactory;
use crate::entity::EntityFacade;

const INBOUND: &str = "moqui.chat.ChatBridgeInbound";
/// The threads that fetch at once on a node.
const WORKERS: usize = 4;
/// The batches of one source, and of all, that wait for their files at most.
const WAITING_SOURCE: i64 = 50;
const WAITING_ALL: i64 = 1000;
/// How long a claimed batch is one node's: past the longest `process#Inbound` fetches a batch's files.
const FILES_LEASE_MILLIS: i64 = 10 * 60_000;

pub(super) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, check_bridge_files)?;
    rust_service!(map, wake_bridge_files)?;
    Ok(())
}

/// The sources whose files this node fetches now, one a thread.
#[derive(Default)]
struct Files {
    running: Mutex<HashSet<String>>,
}

fn check_bridge_files(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let factory = current_factory().ok_or_else(|| LibError::new("no execution context"))?;
    let state = if super::is_started(&factory) {
        let waiting = |source: Option<&str>| {
            let mut find = facade
                .find(INBOUND)?
                .condition(Condition::is_not_null("filesDate"))
                .disable_authz();
            if let Some(source) = source {
                find = find.eq("filesSource", Value::string(source));
            }
            find.count()
        };
        let source = param(parameters, "filesSource").unwrap_or_default();
        if waiting(Some(&source))? >= WAITING_SOURCE || waiting(None)? >= WAITING_ALL {
            tracing::warn!("chat bridge files: as many of {source} as may wait do; a message goes without its files");
            "none"
        } else {
            "later"
        }
    } else {
        "now"
    };
    Ok(BTreeMap::from([("state".to_string(), Value::string(state))]))
}

fn wake_bridge_files(
    _parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    if let Some(factory) = current_factory() {
        wake(&factory);
    }
    Ok(BTreeMap::new())
}

/// Start a thread for each batch that waits for its files, up to [`WORKERS`]. Nothing where the bridge worker does not
/// run; what fails is logged and waits for the next round.
pub(super) fn wake(factory: &Arc<ExecutionContextFactory>) {
    while super::is_started(factory) && !factory.is_shutting_down() {
        let claimed = match claim(factory) {
            Ok(claimed) => claimed,
            Err(error) => {
                tracing::error!("the waiting files of chat bridge messages could not be read: {error}");
                return;
            }
        };
        let Some(batch) = claimed else { return };
        let (weak, source) = (Arc::downgrade(factory), batch.source.clone());
        let started = factory.spawn_background("moqui-chat-files", move || {
            let mut next = Some(batch);
            while let Some(batch) = next.take() {
                let Some(factory) = weak.upgrade().filter(|factory| !factory.is_shutting_down()) else {
                    return;
                };
                let context = factory.new_context();
                let _entered = context.enter();
                let _authz = context.disable_authz();
                work(&batch);
                lock(&files(&factory).running).remove(&batch.source);
                next = claim(&factory).unwrap_or_else(|error| {
                    tracing::error!("the waiting files of chat bridge messages could not be read: {error}");
                    None
                });
            }
        });
        if let Err(error) = started {
            tracing::error!("the files of a chat bridge message are not fetched yet: {error}");
            lock(&files(factory).running).remove(&source);
            return;
        }
    }
}

fn files(factory: &ExecutionContextFactory) -> Arc<Files> {
    factory.extension(|_| Files::default())
}

/// A batch this node took.
struct Batch {
    bridge_id: String,
    transaction_id: String,
    source: String,
}

fn work(batch: &Batch) {
    let parameters = BTreeMap::from([
        ("chatBridgeId".to_string(), Value::string(&batch.bridge_id)),
        ("transactionId".to_string(), Value::string(&batch.transaction_id)),
        ("fetchFiles".to_string(), Value::Bool(true)),
        ("followUp".to_string(), Value::Bool(true)),
    ]);
    let run = std::panic::AssertUnwindSafe(|| {
        crate::service::shell::call_tolerant("org.moqui.chat.ChatBridgeServices.process#Inbound", &parameters)
    });
    let failed = match std::panic::catch_unwind(run) {
        Ok(Ok(_)) => return,
        Ok(Err(error)) => error.to_string(),
        Err(_) => "it panicked".to_string(),
    };
    tracing::error!(
        "chat bridge {} transaction {}: its files were not worked: {failed}",
        batch.bridge_id,
        batch.transaction_id
    );
}

/// Take the oldest batch whose files are due, of a source this node fetches nothing of, or None: none is due, or
/// [`WORKERS`] threads run.
fn claim(factory: &ExecutionContextFactory) -> Result<Option<Batch>, LibError> {
    let Some(facade) = factory.entity() else {
        return Ok(None);
    };
    let files = files(factory);
    let now = now_millis();
    if lock(&files.running).len() >= WORKERS {
        return Ok(None);
    }
    // a disabled or held bridge's wait until it goes on; each bridge is asked about once
    let mut stopped: BTreeMap<String, bool> = BTreeMap::new();
    let due = facade
        .find(INBOUND)?
        .condition(Condition::less_equal("filesDate", super::stamp(now)))
        .select_field("chatBridgeId")
        .select_field("transactionId")
        .select_field("filesSource")
        .order_by("receivedDate", false)
        .limit(WAITING_ALL)
        .disable_authz()
        .list()?;
    for row in due.values() {
        let batch = Batch {
            bridge_id: text_of(row, "chatBridgeId").unwrap_or_default(),
            transaction_id: text_of(row, "transactionId").unwrap_or_default(),
            source: text_of(row, "filesSource").unwrap_or_default(),
        };
        if !stopped.contains_key(&batch.bridge_id) {
            let bridge = facade
                .find(super::BRIDGE)?
                .eq("chatBridgeId", Value::string(&batch.bridge_id))
                .disable_authz()
                .one()?;
            let is_stopped = bridge.is_some_and(|row| super::is_stopped(factory, &facade, &row));
            stopped.insert(batch.bridge_id.clone(), is_stopped);
        }
        if stopped[&batch.bridge_id] {
            continue;
        }
        {
            let mut running = lock(&files.running);
            if running.len() >= WORKERS {
                return Ok(None);
            }
            if !running.insert(batch.source.clone()) {
                continue;
            }
        }
        match take(&facade, &batch, now) {
            Ok(true) => return Ok(Some(batch)),
            // another node has it
            Ok(false) => {}
            Err(error) => {
                lock(&files.running).remove(&batch.source);
                return Err(error);
            }
        }
        lock(&files.running).remove(&batch.source);
    }
    Ok(None)
}

/// Move the batch's `filesDate` on by the lease when it is still due.
fn take(facade: &EntityFacade, batch: &Batch, now: i64) -> Result<bool, LibError> {
    force_new(facade, INBOUND, || {
        let changed = facade
            .find(INBOUND)?
            .eq("chatBridgeId", Value::string(&batch.bridge_id))
            .eq("transactionId", Value::string(&batch.transaction_id))
            .condition(Condition::less_equal("filesDate", super::stamp(now)))
            .disable_authz()
            .update_all([(
                "filesDate".to_string(),
                super::stamp(now.saturating_add(FILES_LEASE_MILLIS)),
            )])?;
        Ok(changed > 0)
    })
}
