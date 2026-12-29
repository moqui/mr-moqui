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

//! This node's XMPP sessions by user (docs/interfaces/XMPP.md "Sessions").
//!
//! - **Chat pushes.** The host subscribes to the notification bus as `/notws` does and hands each chat push here
//!   ([`Registry::deliver_notice`]): the same `chatRoom:`, `chatUser:` and `userStatus` messages the web client gets,
//!   to every session of the users the push names. So web and XMPP see the same events, from one source.
//!   A location share's positions for its XMPP contacts come the same way, on `locationShareXmpp:<shareId>` to those
//!   contacts' users only (plans/archive/Location-Sharing.md §3.6).
//! - **Between sessions.** A stanza to another local user's full JID (Jingle, a PEP notification) goes to that session
//!   ([`Registry::route`]): not when the target blocks the sender, at most `xmpp-server@routed-rate` a second (with
//!   `xmpp-server@routed-burst` at once) from one user to another, and never past the target's queue: the stanza is
//!   refused to its sender then, and the target's session goes on (SEC-COM-19). What a user sends other servers has an
//!   allowance too ([`Registry::may_send_remote`]).
//! - **Resumption.** A session whose connection dropped with stream management on waits, detached, for
//!   [`crate::Config::resume_timeout`]; a new connection takes it over by its id ([`Registry::take_detached`]).
//!
//! Sessions are per node: in a cluster, chat reaches every node through the bus, but a stanza between two XMPP sessions
//! reaches only one on the same node.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use minidom::Element;
use moqui_lib::sync::lock;
use serde_json::Value as Json;
use tokio::sync::{mpsc, oneshot, Notify};

/// The topic prefix of a location share's pushes to its XMPP contacts (`locationShareXmpp:<shareId>`, LocationShares.js).
pub const LOCATION_TOPIC: &str = "locationShareXmpp:";
/// How many pushes may wait for one session before it is closed as too slow (the client resumes or reconnects).
pub const QUEUE: usize = 512;
/// How many detached sessions one user may have waiting for resumption; a session dropped past this ends.
pub const DETACHED_PER_USER: usize = 10;
/// The routed stanzas one user may send another a second, and at once, by default (`xmpp-server@routed-rate`,
/// `xmpp-server@routed-burst`).
pub const ROUTED_RATE: f64 = 20.0;
pub const ROUTED_BURST: f64 = 200.0;
/// The (sender, target) pairs whose allowance is kept; past this the full ones are let go.
const ROUTED_PAIRS: usize = 10_000;
/// A user may send other servers this many times what they may send one user here at once: a long contact list's
/// presence at a sign-in, on several devices.
const REMOTE_BURST: f64 = 10.0;
/// What one stanza to a server that has no stream yet takes of that: it is looked up and connected to for it.
const NEW_SERVER: f64 = 8.0;
/// The target of that allowance, no user's id.
const OTHER_SERVERS: &str = "";

/// What became of a stanza routed to another session ([`Registry::route`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Routed {
    Sent,
    /// The target blocks the sender: dropped, as the target would drop it.
    Blocked,
    /// Past the sender's allowance for this target, or the target's queue is full: refused to the sender.
    Limited,
    /// The target's session is gone.
    Closed,
}

/// A block list (bare JIDs) a session shares with the senders that route to it: none until the session read it.
#[derive(Clone, Default)]
pub struct SharedBlocks(Arc<Mutex<Option<HashSet<String>>>>);

impl SharedBlocks {
    pub fn is_read(&self) -> bool {
        lock(&self.0).is_some()
    }

    pub fn set(&self, jids: HashSet<String>) {
        *lock(&self.0) = Some(jids);
    }

    /// The list is read again at its next use.
    pub fn forget(&self) {
        *lock(&self.0) = None;
    }

    /// Whether the list, as read, holds `bare`; false before it is read.
    pub fn holds(&self, bare: &str) -> bool {
        lock(&self.0).as_ref().is_some_and(|jids| jids.contains(bare))
    }

    pub fn jids(&self) -> HashSet<String> {
        lock(&self.0).clone().unwrap_or_default()
    }
}

/// The PEP nodes a session wants notifications of (`<node>+notify` in its capabilities, XEP-0163 §4), shared with who
/// notifies it.
#[derive(Clone, Default)]
pub struct Interests(Arc<Mutex<HashSet<String>>>);

impl Interests {
    /// Take `nodes` in place of what it wanted, which is returned.
    pub fn replace(&self, nodes: HashSet<String>) -> HashSet<String> {
        std::mem::replace(&mut *lock(&self.0), nodes)
    }

    pub fn holds(&self, node: &str) -> bool {
        lock(&self.0).contains(node)
    }

    #[cfg(test)]
    pub fn nodes(&self) -> HashSet<String> {
        lock(&self.0).clone()
    }
}

/// What reaches a session from outside its connection.
#[derive(Debug)]
pub enum Inbound {
    /// A chat push from the notification bus: its topic and its `message`.
    Notice { topic: String, message: Json },
    /// A stanza from another session of this node, already addressed.
    Stanza(Element),
}

/// One session, as others see it.
#[derive(Clone)]
pub struct Entry {
    pub id: u64,
    pub user_id: String,
    pub username: String,
    pub resource: String,
    pub tx: mpsc::Sender<Inbound>,
    /// Set when the queue overflowed, so the session's loop closes it.
    pub overflow: Arc<Notify>,
    pub notify: Interests,
    /// It sent available presence (a client that did not is not sent messages to its bare JID's resources).
    pub available: Arc<AtomicBool>,
    pub carbons: Arc<AtomicBool>,
    /// The session's block list, as it read it (bare JIDs), checked before a routed stanza is queued (SEC-COM-19).
    pub blocked: SharedBlocks,
    /// The session is detached, waiting for its resumption: another user's routed stanzas are not queued for it
    /// (SEC-COM-19, SEC-COM-93).
    pub detached: Arc<AtomicBool>,
}

/// A detached session's hand-over: send it a channel and it sends the session back.
pub type Handover = oneshot::Sender<oneshot::Sender<Box<crate::session::Session>>>;

/// The attached sessions: by id, and the ids of each user's, so a stanza or a push to a user looks at that user's
/// sessions only, not every session of the node (plans/archive/High-Level-Review.md HL-009). Both change together under the
/// one lock.
#[derive(Default)]
struct Sessions {
    by_id: HashMap<u64, Entry>,
    by_user: HashMap<String, Vec<u64>>,
}

impl Sessions {
    fn of_user<'a>(&'a self, user_id: &str) -> impl Iterator<Item = &'a Entry> + 'a {
        self.by_user
            .get(user_id)
            .into_iter()
            .flatten()
            .filter_map(|id| self.by_id.get(id))
    }
}

/// The routed stanza allowances and the limits they are filled by, under one lock.
struct Allowances {
    /// Each (sender user, target user)'s allowance: what is left, and when it was last filled.
    pairs: HashMap<(String, String), (f64, Instant)>,
    rate: f64,
    burst: f64,
}

impl Allowances {
    /// `rate` and `burst` held above 0 and 1, so an allowance always refills in time.
    fn set_limits(&mut self, rate: f64, burst: f64) {
        self.rate = rate.max(0.001);
        self.burst = burst.max(1.0);
    }
}

pub struct Registry {
    sessions: Mutex<Sessions>,
    detached: Mutex<HashMap<String, (String, Handover)>>,
    next: AtomicU64,
    routed: Mutex<Allowances>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::with_limits(ROUTED_RATE, ROUTED_BURST)
    }
}

impl Registry {
    /// A registry whose routed stanzas are held to `rate` a second, `burst` at once, from one user to another.
    pub fn with_limits(rate: f64, burst: f64) -> Self {
        let mut routed = Allowances {
            pairs: HashMap::new(),
            rate: 0.0,
            burst: 0.0,
        };
        routed.set_limits(rate, burst);
        Self {
            sessions: Mutex::default(),
            detached: Mutex::default(),
            next: AtomicU64::default(),
            routed: Mutex::new(routed),
        }
    }

    /// Hold the routed stanzas sent from now on to `rate` a second and `burst` at once (the server's settings taken
    /// while it runs, [`crate::Server::apply`]); an allowance already filled past a lower `burst` is cut to it as it is
    /// next taken from.
    pub fn set_limits(&self, rate: f64, burst: f64) {
        lock(&self.routed).set_limits(rate, burst);
    }

    /// Route `stanza` from user `sender` (bare JID `sender_bare`) to another user's session `entry` (SEC-COM-19): dropped
    /// when the target blocks the sender, refused past the sender's allowance for that target or when the target's
    /// queue is full (the target's session is never closed for it: the sender is told); a user's own sessions are not
    /// held to an allowance.
    pub fn route(&self, sender: &str, sender_bare: &str, entry: &Entry, stanza: Element) -> Routed {
        if entry.blocks(sender_bare) {
            return Routed::Blocked;
        }
        if sender != entry.user_id && !self.take_allowance(sender, &entry.user_id, 1.0) {
            return Routed::Limited;
        }
        match entry.tx.try_send(Inbound::Stanza(stanza)) {
            Ok(()) => Routed::Sent,
            Err(mpsc::error::TrySendError::Full(_)) => Routed::Limited,
            Err(mpsc::error::TrySendError::Closed(_)) => Routed::Closed,
        }
    }

    /// Whether user `sender` may send one more stanza to another server, which takes it from their allowance for all of
    /// them ([`REMOTE_BURST`]): more of it for a server not `reached` yet, so that no user has this one connect to
    /// servers without end.
    pub fn may_send_remote(&self, sender: &str, reached: bool) -> bool {
        self.take_allowance(sender, OTHER_SERVERS, if reached { 1.0 } else { NEW_SERVER })
    }

    /// Take `count` from `sender`'s allowance for `target`, filled at the rate since it was last taken from.
    fn take_allowance(&self, sender: &str, target: &str, count: f64) -> bool {
        let now = Instant::now();
        let mut routed = lock(&self.routed);
        let (rate, one) = (routed.rate, routed.burst);
        let burst_for = |target: &str| {
            if target == OTHER_SERVERS {
                one * REMOTE_BURST
            } else {
                one
            }
        };
        let burst = burst_for(target);
        let pairs = &mut routed.pairs;
        if pairs.len() >= ROUTED_PAIRS {
            pairs.retain(|(_, target), (left, at)| {
                *left + now.duration_since(*at).as_secs_f64() * rate < burst_for(target)
            });
            // none full again (a low rate): the pair used longest ago goes, so the map stays bounded
            while pairs.len() >= ROUTED_PAIRS {
                let Some(oldest) = pairs.iter().min_by_key(|(_, (_, at))| *at).map(|(key, _)| key.clone()) else {
                    break;
                };
                pairs.remove(&oldest);
            }
        }
        let (left, at) = pairs
            .entry((sender.to_string(), target.to_string()))
            .or_insert((burst, now));
        *left = (*left + now.duration_since(*at).as_secs_f64() * rate).min(burst);
        *at = now;
        if *left < count {
            return false;
        }
        *left -= count;
        true
    }

    pub fn next_id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn register(&self, entry: Entry) {
        let mut sessions = lock(&self.sessions);
        // a session registered again (the same id) is indexed once
        if let Some(old) = sessions.by_id.remove(&entry.id) {
            if let Some(ids) = sessions.by_user.get_mut(&old.user_id) {
                ids.retain(|known| *known != old.id);
            }
        }
        sessions
            .by_user
            .entry(entry.user_id.clone())
            .or_default()
            .push(entry.id);
        sessions.by_id.insert(entry.id, entry);
    }

    pub fn unregister(&self, id: u64) {
        let mut sessions = lock(&self.sessions);
        let Some(entry) = sessions.by_id.remove(&id) else {
            return;
        };
        if let Some(ids) = sessions.by_user.get_mut(&entry.user_id) {
            ids.retain(|known| *known != id);
            if ids.is_empty() {
                sessions.by_user.remove(&entry.user_id);
            }
        }
    }

    pub fn sessions_of(&self, user_id: &str) -> Vec<Entry> {
        lock(&self.sessions).of_user(user_id).cloned().collect()
    }

    pub fn has_user(&self, user_id: &str) -> bool {
        lock(&self.sessions).by_user.contains_key(user_id)
    }

    /// The session of a user's full JID resource.
    pub fn session(&self, user_id: &str, resource: &str) -> Option<Entry> {
        lock(&self.sessions)
            .of_user(user_id)
            .find(|entry| entry.resource == resource)
            .cloned()
    }

    /// The sessions of the users the push names (`userIds`), each sent its topic and message.
    pub fn deliver_notice(&self, body: &Json) {
        let Some(topic) = body.get("topic").and_then(Json::as_str) else {
            return;
        };
        // a location share's positions and its end for its XMPP contacts, and the owner's headline
        // (plans/archive/Location-Sharing.md §3.6): the same users' browsers that follow every topic (WebrootChat.js registers
        // ALL) get them too, as theirs
        if !(topic.starts_with("chatRoom:")
            || topic.starts_with("chatUser:")
            || topic == "userStatus"
            || topic.starts_with(LOCATION_TOPIC))
        {
            return;
        }
        let users: HashSet<&str> = body
            .get("userIds")
            .and_then(Json::as_array)
            .map(|users| users.iter().filter_map(Json::as_str).collect())
            .unwrap_or_default();
        if users.is_empty() {
            return;
        }
        let message = body.get("message").cloned().unwrap_or(Json::Null);
        let targets: Vec<Entry> = {
            let sessions = lock(&self.sessions);
            users
                .iter()
                .flat_map(|user_id| sessions.of_user(user_id).cloned())
                .collect()
        };
        for entry in targets {
            self.send(
                &entry,
                Inbound::Notice {
                    topic: topic.to_string(),
                    message: message.clone(),
                },
            );
        }
    }

    /// Send to one session; a session whose queue is full is told to close.
    pub fn send(&self, entry: &Entry, inbound: Inbound) -> bool {
        match entry.tx.try_send(inbound) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => {
                entry.overflow.notify_one();
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        }
    }

    /// Keep a detached session for its user under its stream management id; false when the user has
    /// [`DETACHED_PER_USER`] waiting already, and this one is not kept.
    pub fn detach(&self, sm_id: &str, user_id: &str, handover: Handover) -> bool {
        let mut detached = lock(&self.detached);
        if detached.values().filter(|(owner, _)| owner == user_id).count() >= DETACHED_PER_USER {
            return false;
        }
        detached.insert(sm_id.to_string(), (user_id.to_string(), handover));
        true
    }

    pub fn forget_detached(&self, sm_id: &str) {
        lock(&self.detached).remove(sm_id);
    }

    /// The detached session `sm_id` of `user_id`, taken over; None when there is none (it timed out, or is another's).
    pub async fn take_detached(&self, sm_id: &str, user_id: &str) -> Option<Box<crate::session::Session>> {
        let handover = {
            let mut detached = lock(&self.detached);
            match detached.get(sm_id) {
                Some((owner, _)) if owner == user_id => detached.remove(sm_id).map(|(_, handover)| handover),
                _ => None,
            }
        }?;
        let (tx, rx) = oneshot::channel();
        handover.send(tx).ok()?;
        rx.await.ok()
    }

    /// Whether any session, attached or detached, has this user (for presence when the last one goes).
    pub fn has_detached_for(&self, user_id: &str) -> bool {
        lock(&self.detached).values().any(|(owner, _)| owner == user_id)
    }
}

impl Entry {
    /// Whether the session's block list, as it read it, holds `bare`; false before it read it.
    pub fn blocks(&self, bare: &str) -> bool {
        self.blocked.holds(bare)
    }

    pub fn is_available(&self) -> bool {
        self.available.load(Ordering::Relaxed)
    }

    pub fn is_detached(&self) -> bool {
        self.detached.load(Ordering::Relaxed)
    }

    pub fn has_carbons(&self) -> bool {
        self.carbons.load(Ordering::Relaxed)
    }
}

/// New shared flags for an entry.
pub fn flags() -> (Arc<AtomicBool>, Arc<AtomicBool>) {
    (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)))
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
