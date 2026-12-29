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
//! The messages the webhooks of an iMessage bridge named: a webhook is answered at once, and what it names is read from
//! the bridge's own Mac on a thread of that bridge, one message after the other, so a Mac that answers slowly holds up
//! nobody but its owner. A message named again while it waits is read once, as it is then. A bridge has at most
//! [`MAX_WAITING`] waiting and a node reads for at most [`MAX_READING`] bridges at once; what a webhook names past them,
//! and what could not be read, the catch-up takes.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Weak};
use std::time::Duration;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::service::chat_bridge::replay_finish;
use moqui_lib::sync::lock;

use super::events::{Inbound, Taken};
use super::sync::slot_of;
use super::{Config, Inner};

/// How long the read of a message a webhook named may take.
const FETCH: Duration = Duration::from_secs(10);
/// The most messages of a bridge that wait to be read.
const MAX_WAITING: usize = 500;
/// The most bridges a node reads named messages for at once.
const MAX_READING: usize = 32;

/// A message a webhook named.
pub(super) struct Named {
    pub(super) guid: String,
    /// The webhook's event, held against a repeat until the message is read; none when an edge node's queue holds it.
    pub(super) event: Option<String>,
}

/// The bridges read for now, each with the messages that wait.
#[derive(Default)]
pub(super) struct Reading(HashMap<String, VecDeque<Named>>);

impl Reading {
    /// Whether nothing is being read.
    #[cfg(test)]
    pub(super) fn is_idle(&self) -> bool {
        self.0.is_empty()
    }

    /// Bridge `bridge_id` was named a message: whether it is read, and whether a thread must start for it.
    fn add(&mut self, bridge_id: &str, named: Named) -> (bool, bool) {
        if let Some(waiting) = self.0.get_mut(bridge_id) {
            if waiting.len() >= MAX_WAITING {
                return (false, false);
            }
            waiting.push_back(named);
            return (true, false);
        }
        if self.0.len() >= MAX_READING {
            return (false, false);
        }
        self.0.insert(bridge_id.to_string(), VecDeque::from([named]));
        (true, true)
    }

    /// The next message of bridge `bridge_id` with every later one of the same guid, else none and it is read for no
    /// longer.
    fn next(&mut self, bridge_id: &str) -> Option<(String, Vec<String>)> {
        let first = self.0.get_mut(bridge_id).and_then(VecDeque::pop_front);
        let Some(first) = first else {
            self.0.remove(bridge_id);
            return None;
        };
        let mut events: Vec<String> = first.event.into_iter().collect();
        if let Some(waiting) = self.0.get_mut(bridge_id) {
            waiting.retain_mut(|named| {
                let same = named.guid == first.guid;
                if same {
                    events.extend(named.event.take());
                }
                !same
            });
        }
        Some((first.guid, events))
    }
}

/// Read the message `named` of bridge `bridge_id` soon: false when it is left to the catch-up.
pub(super) fn read_soon(
    inner: &Arc<Inner>,
    factory: &Arc<ExecutionContextFactory>,
    bridge_id: &str,
    named: Named,
) -> bool {
    let (taken, start) = lock(&inner.named).add(bridge_id, named);
    if !start {
        return taken;
    }
    let (reader, weak, id) = (Arc::clone(inner), Arc::downgrade(factory), bridge_id.to_string());
    let started = factory.spawn_background("moqui-imessage-in", move || read(&reader, &weak, &id));
    if let Err(error) = started {
        tracing::warn!("iMessage bridge {bridge_id}: its named messages are left to the catch-up: {error}");
        lock(&inner.named).0.remove(bridge_id);
        return false;
    }
    true
}

/// The thread of bridge `bridge_id`: each message named, until none waits.
fn read(inner: &Arc<Inner>, weak: &Weak<ExecutionContextFactory>, bridge_id: &str) {
    loop {
        let factory = weak.upgrade().filter(|factory| !factory.is_shutting_down());
        let Some(factory) = factory else {
            lock(&inner.named).0.remove(bridge_id);
            return;
        };
        let next = lock(&inner.named).next(bridge_id);
        let Some((guid, events)) = next else { return };
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let work = std::panic::AssertUnwindSafe(|| read_one(inner, &factory, bridge_id, &guid));
        let read = std::panic::catch_unwind(work).unwrap_or_else(|_| {
            tracing::error!("iMessage bridge {bridge_id}: the read of message {guid} failed");
            false
        });
        for event in events {
            replay_finish(bridge_id, &event, read);
        }
    }
}

/// Take message `guid` as the Mac answers it on the adapter's own connection, never the webhook's body: whether it was
/// read and taken, or needs no other try.
fn read_one(inner: &Arc<Inner>, factory: &ExecutionContextFactory, bridge_id: &str, guid: &str) -> bool {
    let Some(facade) = factory.entity() else {
        return false;
    };
    let slot = match slot_of(&facade, bridge_id) {
        Ok(Some(slot)) => slot,
        Ok(None) => return true,
        Err(error) => {
            tracing::warn!("iMessage bridge {bridge_id} was not read: {error}");
            return false;
        }
    };
    let config = Config::of(&slot.info.config);
    if slot.status == "CbsDisabled" || config.check().is_err() {
        return false;
    }
    match inner.api(&config).message(guid, Some(FETCH)) {
        Ok(Some(message)) => {
            let now = jiff::Timestamp::now().as_millisecond();
            Inbound::new(inner, &facade, &slot.info, &config, now).apply(&message, true) != Taken::Failed
        }
        Ok(None) => true,
        Err(error) => {
            tracing::info!(
                "iMessage bridge {bridge_id}: message {guid} of a webhook was not fetched: {}",
                config.scrub(&error.text())
            );
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Named, Reading, MAX_READING, MAX_WAITING};

    fn named(guid: &str, event: &str) -> Named {
        Named {
            guid: guid.to_string(),
            event: Some(event.to_string()),
        }
    }

    /// A bridge's messages are read in the order they were named, one named again while it waits once, and a bridge
    /// whose line is full leaves room for the others'.
    #[test]
    fn a_bridge_reads_in_order_and_each_message_once() {
        let mut reading = Reading::default();
        assert_eq!(reading.add("A", named("one", "e1")), (true, true));
        for (guid, event) in [("two", "e2"), ("one", "e3"), ("three", "e4")] {
            assert_eq!(reading.add("A", named(guid, event)), (true, false));
        }
        let texts = |events: &[&str]| events.iter().map(|event| (*event).to_string()).collect::<Vec<_>>();
        assert_eq!(reading.next("A"), Some(("one".to_string(), texts(&["e1", "e3"]))));
        assert_eq!(reading.next("A"), Some(("two".to_string(), texts(&["e2"]))));
        for n in 0..MAX_WAITING {
            reading.add("A", named(&format!("more{n}"), "e"));
        }
        assert_eq!(reading.add("A", named("last", "e")), (false, false));
        for n in 1..MAX_READING {
            assert_eq!(reading.add(&format!("B{n}"), named("one", "e")), (true, true));
        }
        assert_eq!(reading.add("C", named("one", "e")), (false, false));
        while reading.next("B1").is_some() {}
        assert_eq!(reading.add("C", named("one", "e")), (true, true));
    }
}
