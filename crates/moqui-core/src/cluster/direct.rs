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

//! A message to one member, not a broadcast (plans/archive/Comms-Framework.md §6.3, "Cluster"): a call's signaling goes to the
//! node holding its media, and its replies come back to the node holding the socket. [`send_to`] posts once over the
//! same transport as [`super::publish`], from a bounded queue and a thread of its own for each member ([`super::lanes`]), so a
//! burst of ICE candidates neither waits behind cache invalidations or another member that hangs, nor is retried after it
//! has gone stale. What waits for one member goes as one
//! batch ([`super::Sender::post_batch`]), in order. A full queue is refused at once, so the
//! caller can answer `overloaded`.
//!
//! The body names its target (`"target": instanceId`). The notify transport reaches every notify member with one
//! NOTIFY, so the receiver drops a message that is not for it; [`for_this_member`] is that check.

use std::time::{Duration, Instant};

use moqui_lib::sync::lock;

use super::lanes::Way;
use super::{
    is_live, linked_state, load_members, sender_or_warn, trim_base, window_millis, BatchOutcome, ClusterState,
    PostOutcome, PEER_BYTES,
};
use crate::context::{Error, ExecutionContextFactory};
use crate::entity::EntityFacade;
use crate::notify::{self, TopicMessage};

/// Messages waiting for one member. Past this, or past [`PEER_BYTES`], a send is refused.
pub const DIRECT_LIMIT: usize = 1_024;
/// A member's address is read again after this.
const MEMBER_URL_TTL: Duration = Duration::from_secs(10);

/// The topics and payloads that wait for one member, in order.
#[derive(Default)]
pub(super) struct Waiting {
    messages: Vec<(&'static str, Vec<u8>)>,
    bytes: usize,
}

static DIRECT: Way<Waiting> = Way {
    name: "moqui-cluster-direct",
    lanes: |state| &state.direct,
    post,
    // each is sent once, and who sent it does not wait for it
    lost: |_, _| (),
};

/// Sends `message` on `topic` to the member `instance_id` only: over the edge link when that is the node at the
/// link's other end ([`crate::edge::signal`]), published on this process's bus when that is this member (or the
/// factory is in no cluster), else queued for one post to that member.
///
/// # Errors
///
/// When the member is not live, the message is too big, or the member has too many waiting (`overloaded`).
pub fn send_to(
    facade: &EntityFacade,
    instance_id: &str,
    topic: &'static str,
    message: &TopicMessage,
) -> Result<(), Error> {
    if instance_id.is_empty() {
        return Err(Error::new("no member to send to"));
    }
    // the other end of an edge link is no member of this cluster: its message goes over the link while it is up
    // (plans/archive/Edge-Node.md §5.4, E7)
    if let Some(sent) = crate::edge::signal::send(instance_id, topic, message) {
        return sent.map_err(|err| Error::new(err.message().to_string()));
    }
    let Some(state) = linked_state(facade) else {
        return notify::publish(topic, message);
    };
    if state.instance_id() == instance_id {
        return notify::publish(topic, message);
    }
    let Some(factory) = lock(&state.factory).upgrade() else {
        return Err(Error::new("the cluster is stopped"));
    };
    let base = member_url(&state, &factory, facade, instance_id)?;
    let payload = super::payload_bytes(message)?;
    DIRECT.put(&state, &base, |waiting| {
        let is_full = waiting.bytes > 0 && waiting.bytes + payload.len() > PEER_BYTES;
        if is_full || waiting.messages.len() >= DIRECT_LIMIT {
            return Err(Error::new("overloaded"));
        }
        waiting.bytes += payload.len();
        waiting.messages.push((topic, payload));
        Ok(())
    })
}

/// Whether a message sent with [`send_to`] is for this member: its body's `target` is this member's id. A factory in
/// no cluster takes every message.
pub fn for_this_member(factory: &ExecutionContextFactory, message: &TopicMessage) -> bool {
    let Some(target) = message.body.get("target").and_then(serde_json::Value::as_str) else {
        return false;
    };
    match super::instance_id(factory) {
        Some(own) => own == target,
        None => true,
    }
}

pub(super) fn member_url(
    state: &ClusterState,
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    instance_id: &str,
) -> Result<String, Error> {
    if let Some((url, at)) = lock(&state.member_urls).get(instance_id) {
        if at.elapsed() < MEMBER_URL_TTL {
            return Ok(url.clone());
        }
    }
    let now = super::db_now(facade);
    let window = window_millis(factory);
    let own = lock(&state.member).clone();
    let member = load_members(facade)?
        .into_iter()
        .find(|m| m.instance_id == instance_id && is_live(m.heartbeat, now, window))
        .ok_or_else(|| Error::new(format!("cluster member {instance_id} is not live")))?;
    // only a member of this cluster's material gets its messages (SEC-CLU-04)
    if !super::same_material(&member, own.as_ref()) {
        return Err(Error::new(format!(
            "cluster member {instance_id} names another session key or cluster certificate"
        )));
    }
    let url = trim_base(&member.base_url);
    lock(&state.member_urls).insert(instance_id.to_string(), (url.clone(), Instant::now()));
    Ok(url)
}

/// Post what waited for the member at `base`, once and all in one batch and in order (an offer before its candidates): a signaling
/// frame that waited for a retry is stale, and the client renegotiates.
fn post(state: &ClusterState, base: &str, waiting: Waiting) {
    let Some(sender) = sender_or_warn(state) else {
        return;
    };
    let posted: Vec<(&str, &[u8])> = waiting
        .messages
        .iter()
        .map(|(topic, payload)| (*topic, payload.as_slice()))
        .collect();
    let BatchOutcome { outcomes, failed } = sender.post_batch(base, &posted);
    for ((topic, _), outcome) in posted.iter().zip(&outcomes) {
        if let PostOutcome::Rejected(status) = outcome {
            tracing::warn!(base_url = %base, topic, status, "cluster direct message rejected");
        }
    }
    if let Some(err) = failed {
        let topic = posted.get(outcomes.len()).map_or("", |(topic, _)| *topic);
        let left = posted.len().saturating_sub(outcomes.len());
        tracing::warn!("cluster direct post to {base} failed for topic {topic} ({left} messages lost): {err}");
    }
}
