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

//! The newest of what changes all the time, to one member: where the people of a room are (moqui-host `notws/room.rs`). A
//! message that waits is replaced by the next of its key, so a slow member gets the last one and no queue grows; one that is
//! lost is followed by another. Each member has a thread and a place of its own here, apart from [`super::direct`], so that
//! none of it holds up a call's signaling, nor a slow member the others.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_lib::sync::{lock, wait_timeout};

use super::{direct, linked_state, BatchOutcome, ClusterState};
use crate::context::Error;
use crate::entity::EntityFacade;
use crate::notify::{self, TopicMessage};

/// Messages of different keys waiting for one member. Past this one is refused.
const WAITING_LIMIT: usize = 512;
/// How long a member's thread waits for more before it ends.
const IDLE: Duration = Duration::from_secs(30);
/// A member whose post failed is sent nothing for this long.
const DOWN_FOR: Duration = Duration::from_secs(5);

/// What waits for one member, in the order its key was first queued.
#[derive(Default)]
pub(super) struct Waiting {
    messages: Vec<(String, &'static str, Vec<u8>)>,
    sending: bool,
    down: Option<Instant>,
}

pub(super) type LatestQueues = HashMap<String, Waiting>;

/// Send `message` on `topic` to the live member `instance_id`, in place of one of the same `key` that still waits. A failed
/// post is not tried again. On this process's bus when that is this member, or the factory is in no cluster.
///
/// # Errors
///
/// When the member is not live, or is behind with too many keys.
pub fn send_latest(
    facade: &EntityFacade,
    instance_id: &str,
    topic: &'static str,
    key: &str,
    message: &TopicMessage,
) -> Result<(), Error> {
    let Some(state) = linked_state(facade).filter(|state| state.instance_id() != instance_id) else {
        return notify::publish(topic, message);
    };
    let Some(factory) = lock(&state.factory).upgrade() else {
        return Err(Error::new("the cluster is stopped"));
    };
    let base = direct::member_url(&state, &factory, facade, instance_id)?;
    let payload = super::payload_bytes(message)?;
    let mut queues = lock(&state.latest);
    let waiting = queues.entry(base.clone()).or_default();
    if waiting.down.is_some_and(|since| since.elapsed() < DOWN_FOR) {
        return Ok(());
    }
    if let Some(same) = waiting
        .messages
        .iter_mut()
        .find(|(held, of, _)| held == key && *of == topic)
    {
        same.2 = payload;
    } else if waiting.messages.len() >= WAITING_LIMIT {
        return Err(Error::new("overloaded"));
    } else {
        waiting.messages.push((key.to_string(), topic, payload));
    }
    if waiting.sending {
        state.latest_ready.notify_all();
        return Ok(());
    }
    waiting.sending = true;
    let running = Arc::clone(&state);
    let spawned = std::thread::Builder::new()
        .name("moqui-cluster-latest".to_string())
        .spawn(move || send_loop(&running, &base));
    if let Err(err) = spawned {
        waiting.sending = false;
        tracing::error!("a cluster member's sender thread did not start: {err}");
    }
    Ok(())
}

fn send_loop(state: &ClusterState, base: &str) {
    loop {
        let batch = {
            let mut queues = lock(&state.latest);
            let until = Instant::now() + IDLE;
            loop {
                let Some(waiting) = queues.get_mut(base) else { return };
                if !waiting.messages.is_empty() {
                    break std::mem::take(&mut waiting.messages);
                }
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    queues.remove(base);
                    return;
                }
                queues = wait_timeout(&state.latest_ready, queues, left).0;
            }
        };
        let Some(sender) = state.sender() else { continue };
        let posted: Vec<(&str, &[u8])> = batch
            .iter()
            .map(|(_, topic, payload)| (*topic, payload.as_slice()))
            .collect();
        let sent = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sender.post_batch(base, &posted)));
        let failed = match sent {
            Ok(BatchOutcome { failed: None, .. }) => continue,
            Ok(BatchOutcome { failed: Some(err), .. }) => err.to_string(),
            Err(_) => "the post panicked".to_string(),
        };
        tracing::debug!("not sent to the cluster member {base}: {failed}");
        if let Some(waiting) = lock(&state.latest).get_mut(base) {
            waiting.down = Some(Instant::now());
            waiting.messages.clear();
        }
    }
}
