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

//! In-process topic bus. Listeners run on the publishing thread. This process only.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

use crate::context::Error;

/// Cache invalidation topic. Cluster fan-out is [`crate::cluster::publish`], not a subscriber of this bus.
pub const ENTITY_CACHE_INVALIDATE: &str = "entity-cache-invalidate";

/// Notification topic. A repeated `message_id` is delivered once until it ages out of the recent set.
pub const NOTIFICATION_MESSAGE: &str = "notification-message";

/// A co-edited document's update or presence from another server (moqui-collab), for that server's editors.
pub const COLLAB_UPDATE: &str = "collab-update";

/// A call's state changed in a way that may change its members' meeting-board grants (a leg left, a board closed, a
/// guest removed), `{"callSessionId"}`: every server asks those grants again at its next co-editing tick
/// (`CollabServices.recheck#MeetingBoards`, moqui-collab `recheck_meeting`).
pub const COLLAB_RECHECK: &str = "collab-recheck";

/// Web sessions ended on one server (`end#UserVisit`, a logout), `{"sessionIds": [..]}`, so every server stops serving its
/// live copy; with `movedTo` beside it the session has that id now, and `movingId` with `movingTo` names one that ends soon.
pub const SESSION_END: &str = "session-end";

/// A call's signaling and control for the node holding its media, or a reply for the node holding a leg's socket
/// (plans/archive/Comms-Framework.md §6.3), sent to that one member ([`crate::cluster::send_to`]) with its `target` in the body.
pub const RTC_SIGNAL: &str = "rtc-signal";

/// A timed override of a logging or telemetry setting set, extended or reverted on one server (Monitor › Settings,
/// plans/archive/Monitor-Settings.md), `{"op": "set"|"revert"|"revertAll", ..}`, so every running server applies it.
pub const RUNTIME_SETTINGS: &str = "runtime-settings";

/// A component deployed or updated from a database repository on one server (System › Components,
/// plans/archive/Component-Deploy.md), `{"componentName", "action": "deploy"|"update", "from", "to"}`, so every running server
/// writes its files from the shared repository and loads it; its data is in the shared database already.
pub const COMPONENT_DEPLOY: &str = "component-deploy";

/// A CalcGrid document was edited, saved or reverted on one server (moqui-calc, plans/archive/IronCalc-DB.md), `{"doc",
/// "seq", "userId", "kind"}`: every server brings its rooms of the document up to `seq` from the document's edit log
/// and tells their viewers.
pub const CALC_UPDATE: &str = "calc-update";

/// Where a viewer of a CalcGrid document is, from one server's socket (`{"doc", "client", "userId", "name", "sheet",
/// "area", "left"}`), for the viewers of the document on the others.
pub const CALC_PRESENCE: &str = "calc-presence";

/// A local node's replication notes for the member of its cluster that sends replication (plans/archive/Edge-Node2.md §4.4,
/// "Work from the pool to the edge node"), `{"from", "notes": [[entity, key], ..], "whole": [entity, ..]}`: that member
/// takes them, the others drop them (`crate::edge::replica::sender`).
pub const EDGE_REPLICA_NOTE: &str = "edge-replica-note";

/// A web protection ban made or lifted on one server (plans/archive/Edge-Node2.md §4.3), `{"kind": "ban"|"lift", "address",
/// "seconds", "ban", "from"}`, so the other members of its cluster, and the edge node it is paired with,
/// refuse or serve that client too (the host's `guard_share`).
pub const WEB_BAN: &str = "web-ban";

/// An edge node's host table or replicated copies changed on one member of an edge cluster (plans/archive/Edge-Node2.md
/// §4.6), `{"from", "hosts": bool, "sets": [..]}`, so the other members load their host table again and build again
/// what they keep from those sets (`crate::edge::cluster_state`).
pub const EDGE_STATE: &str = "edge-state";

/// A vault lease approved or revoked on one server (plans/archive/Vault-Instances.md §3.7), `{"leaseId", "member", "kind":
/// "approved"|"revoked"}`, so the member that holds the lease's key opens it, or forgets it, without waiting for its
/// two-second poll of the row (moqui-vault-server `lease`).
pub const VAULT_LEASE: &str = "vault-lease";

/// A presenter session's work for the node that holds its browser worker's link (plans/archive/Assist-Presenter.md
/// §2.2, the node named by `AgentPresenterSession.ownerInstanceId`), `{"member", "action":
/// "next"|"resume"|"end"|"size", "session", "run"}`: the queue's next request, a paused run resumed after an approval
/// decided on another member, the browser closed after the session ended there, or the content tab's new size
/// (moqui-host `presenter::route`).
pub const PRESENTER: &str = "presenter";

/// What a leg of a call said, for the member that hears the call while Assist listens
/// (plans/archive/Machine-Learning.md §2.8, docs/ai/Assist.md "Assist in calls"; the node named by
/// `CallCaptions.assistNodeId`), `{"target", "callSessionId", "callLegId", "text", "askKind"}`: `hear#CallAssist` sends it there
/// when an edge link's delegation brings it to another member, so one node keeps the call's "Yes?" turns and speaking
/// order (moqui-llm `call_assist`).
pub const CALL_ASSIST: &str = "call-assist";
/// A listener change made on one member for every member (`set#Listener`'s `allMembers`, plans/archive/Runtime-Config.md §3.6,
/// RC10), `{"changeId", "from", "user", "listener", "service", "settings": [{"selector", "value"}], "reason", ..}`: each
/// other member makes the same change of itself, once, with its own guards (`crate::listeners::receive`, called from
/// [`crate::cluster::apply_remote`], not a subscriber of this bus).
pub const LISTENER_CHANGE: &str = "listener-change";
/// A member's notice that the keyring changed (a rotation, a pending version made active, an emergency;
/// plans/archive/Sealed-Secrets.md §3.4), `{"purpose"}`: each other member reads its keyring again at the next use of a key
/// ([`crate::seal::keyring::reload_notice`], called from [`crate::cluster::apply_remote`]), so a version refused in an
/// emergency stops verifying at once there.
pub const KEYRING_RELOAD: &str = "keyring-reload";
/// What a git repository's refs reach for its readers changed on one member (a merge request hidden or shown, commits
/// released by a collection, the repository deleted; moqui-git `reach`), `{"repositoryId"}`: each other member drops its
/// set of the commits they reach and builds it again at its next read by id, so none answers from a set it kept for up
/// to two seconds (plans/Dogfood.md DG13). The rows that change are `cache="never"`, so no entity invalidation tells
/// the peers.
pub const GIT_REACH: &str = "git-reach";
/// The link key a managed instance has on the manager changed on one member (plans/archive/Vault-Instances.md §4.4: a
/// revoke, a pairing), `{"appInstanceId", "linkKeyHash"}` with the key pinned from now on (empty after a revoke): each
/// member closes a link of the instance that came with another key, this one too (moqui-host `manage_link`). A member
/// that missed it reads the pinned key at the link's next heartbeat and before each command.
pub const INSTANCE_LINK: &str = "instance-link";
/// Entity Watch between the members of a cluster (`crate::watch::cluster`): `{"from", "tabs"}` when a member has or no
/// longer has browser tabs open, with `"asks"` when it joins and the others are to say whether they have,
/// `{"from", "changes": [..], "all"}` with the keys of the records committed on one, for those that have, and to one
/// member (`target`) the records another member's render read for a tab whose socket it has, or that its tabs are to look
/// at everything once. Keys are hashes, and no values are sent.
pub const ENTITY_WATCH: &str = "entity-watch";
/// What people type into one form together, between the members of a cluster that have them (moqui-host
/// `notws/form.rs`): values nobody saved yet, so this topic is not sent over the notify transport, neither by a member that has
/// it nor to one, as that may keep a message in the database.
pub const FORM_DRAFT: &str = "form-draft";
/// Who is where in the rooms of the notification socket, between the members of a cluster that have people in the same
/// place (moqui-host `notws/room.rs`), each sent to one member (`target`): `{"from", "places"}` the places a member has people
/// in, `{"from", "place", "n", "people"}` those shown there, and `{"from", "place", "say"}` a short message. Where somebody is
/// is never in the database, so this topic is not sent over the notify transport, neither by a member that has it nor to one.
pub const ROOM_PRESENCE: &str = "room-presence";
/// Every topic of the bus, which are also the topics the cluster carries: the transports' receivers take only these.
pub const TOPICS: &[&str] = &[
    ENTITY_CACHE_INVALIDATE,
    NOTIFICATION_MESSAGE,
    COLLAB_UPDATE,
    COLLAB_RECHECK,
    CALC_UPDATE,
    CALC_PRESENCE,
    SESSION_END,
    RTC_SIGNAL,
    RUNTIME_SETTINGS,
    COMPONENT_DEPLOY,
    EDGE_REPLICA_NOTE,
    WEB_BAN,
    EDGE_STATE,
    VAULT_LEASE,
    LISTENER_CHANGE,
    KEYRING_RELOAD,
    PRESENTER,
    GIT_REACH,
    CALL_ASSIST,
    INSTANCE_LINK,
    ENTITY_WATCH,
    FORM_DRAFT,
    ROOM_PRESENCE,
];

const RECENT_IDS: usize = 1024;

/// A published message. `body` is the topic payload. `origin_id` is this process.
#[derive(Clone, Debug)]
pub struct TopicMessage {
    pub origin_id: String,
    pub message_id: String,
    pub body: serde_json::Value,
}

/// Called on the publishing thread.
pub type Listener = Arc<dyn Fn(&TopicMessage) + Send + Sync>;

/// Removes the listener when dropped.
#[must_use = "dropping the subscription removes the listener"]
pub struct Subscription {
    topic: String,
    id: u64,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let mut bus = lock();
        if let Some(slots) = bus.topics.get_mut(&self.topic) {
            slots.retain(|slot| slot.id != self.id);
        }
    }
}

#[derive(Clone)]
struct Slot {
    id: u64,
    listener: Listener,
}

struct Bus {
    topics: HashMap<String, Vec<Slot>>,
    recent: VecDeque<String>,
    seen: HashSet<String>,
    next_id: u64,
}

impl Bus {
    fn new() -> Self {
        let mut bus = Self {
            topics: HashMap::new(),
            recent: VecDeque::new(),
            seen: HashSet::new(),
            next_id: 1,
        };
        bus.ensure();
        bus
    }

    fn ensure(&mut self) {
        for topic in TOPICS {
            self.topics.entry((*topic).to_string()).or_default();
        }
    }

    /// True the first time `id` is seen. A later publish of the same id is dropped until it ages out.
    fn remember(&mut self, id: &str) -> bool {
        if !self.seen.insert(id.to_string()) {
            return false;
        }
        self.recent.push_back(id.to_string());
        while self.recent.len() > RECENT_IDS {
            if let Some(old) = self.recent.pop_front() {
                self.seen.remove(&old);
            }
        }
        true
    }
}

fn lock() -> moqui_lib::sync::MutexGuard<'static, Bus> {
    static BUS: OnceLock<Mutex<Bus>> = OnceLock::new();
    moqui_lib::sync::lock(BUS.get_or_init(|| Mutex::new(Bus::new())))
}

/// This process's origin id, stable for the life of the process.
pub fn origin_id() -> &'static str {
    static ORIGIN: OnceLock<String> = OnceLock::new();
    ORIGIN
        .get_or_init(|| crate::entity::uuid_v4().unwrap_or_else(|_| "local".to_string()))
        .as_str()
}

/// Create the topic maps. Safe to call more than once.
pub fn install() {
    lock().ensure();
}

/// Subscribe to `name`, one of [`TOPICS`].
///
/// # Errors
///
/// Returns an error when `name` is not one of [`TOPICS`].
pub fn subscribe(name: &str, listener: Listener) -> Result<Subscription, Error> {
    let mut bus = lock();
    bus.ensure();
    let id = bus.next_id;
    bus.next_id = bus.next_id.saturating_add(1);
    let slots = bus
        .topics
        .get_mut(name)
        .ok_or_else(|| Error::new(format!("unknown topic {name}")))?;
    slots.push(Slot { id, listener });
    Ok(Subscription {
        topic: name.to_string(),
        id,
    })
}

/// Whether anything listens to `name` in this process: the host's notification socket subscribes to
/// [`NOTIFICATION_MESSAGE`] when it starts, so a command such as `moqui load` has no listener.
pub fn has_listeners(name: &str) -> bool {
    lock().topics.get(name).is_some_and(|slots| !slots.is_empty())
}

/// Deliver `message` to the topic's listeners on this thread, then return.
///
/// A second publish of the same `message_id` on [`NOTIFICATION_MESSAGE`] does not call listeners.
///
/// # Errors
///
/// Returns an error when `name` is not a known topic.
pub fn publish(name: &str, message: &TopicMessage) -> Result<(), Error> {
    let listeners = {
        let mut bus = lock();
        bus.ensure();
        if !bus.topics.contains_key(name) {
            return Err(Error::new(format!("unknown topic {name}")));
        }
        if name == NOTIFICATION_MESSAGE && !message.message_id.is_empty() && !bus.remember(&message.message_id) {
            return Ok(());
        }
        bus.topics.get(name).cloned().unwrap_or_default()
    };
    for slot in listeners {
        (slot.listener)(message);
    }
    Ok(())
}
