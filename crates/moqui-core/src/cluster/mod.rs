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

//! Cluster membership, the shared certificate, and fan-out of the two in-process topics.
//! The HTTPS listener and the peer client are installed later. This wave posts through [`Sender`].
//!
//! Fan-out is not done on the thread that published: the message goes on a queue, and one thread gives it to the live
//! peers, each of which has a queue and a thread of its own (`lanes`), so a peer that hangs holds up what no other hears. An invalidation joins the one already waiting for its entity, which
//! then carries every key written, up to [`KEYS_PER_ENTITY`], and the whole entity past it ([`Queue::push`],
//! plans/archive/High-Level-Review.md HL-017). A peer that may have missed an invalidation (a failed post, a skip while it was
//! down, a message too many for its queue, a return to the live set) gets a clear of every entity cache before anything else ([`PeerCache::dirty`],
//! HL-018). Each peer gets what was waiting for it as one batch, in order
//! ([`Sender::post_batch`]: one gRPC call, or one POST after another). The
//! peer list is kept and read again on each heartbeat.
//!
//! The clear of every entity cache is the recovery of a gap in any topic, so a peer is marked for it whatever it missed:
//! a failed or skipped batch of any topic, and every peer when a message of another topic is dropped from a full queue.
//! A member that receives it ([`recover_missed`]) clears its entity caches and retires the live sessions whose rows are
//! gone, which covers a lost `session-end`, and an edge cluster member loads its host table again and counts every
//! replicated set as changed, which covers a lost `edge-state` (`crate::edge::cluster_state`). The other topics need no
//! more: a co-edited document's open rooms read the
//! state other servers stored at their next tick (moqui-collab `tick`), so a lost `collab-update` is merged and sent to
//! the room's clients within seconds; a notification whose topic persists it is stored before it is pushed, and a client
//! reads its list on load, while one not persisted is a live hint that a closed socket misses on one server too; an RTC
//! signal goes to one member ([`send_to`]) and a call that misses one is set up again by its client; a live setting is in
//! memory only and expires within 24 hours, and an instance that missed one keeps its on-disk value; a component
//! deploy's files are written from the shared repository at the next start of a member that missed it.
//!
//! Each factory keeps its own state (sender, member id, queue, peers): a write or notification fans out only to the
//! peers of the factory whose entity facade made it, so two factories in one process do not post for each other.
//!
//! Whether this member is in a cluster ([`cluster_detected`]), the hook the host's cluster port follows it by and the
//! short checks between heartbeats are `membership` (plans/archive/Runtime-Config.md §3.5).

pub mod conditional;
mod direct;
mod lanes;
mod latest;
pub mod lock;
mod membership;
#[cfg(all(test, feature = "cluster-tls"))]
mod tests;

pub use direct::{for_this_member, send_to, DIRECT_LIMIT};
pub use latest::send_latest;
pub use membership::{cluster_detected, on_membership, MembershipHook};

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use moqui_db::sql::{
    delete as sql_delete, insert as sql_insert, select as sql_select, update as sql_update, Condition, FieldRef,
    LimitOffset,
};
use moqui_lib::codec::hex_encode;
use moqui_lib::env;
use moqui_lib::object::Value;
use moqui_lib::sync::{lock, wait_timeout};
use sha2::{Digest, Sha256};

use crate::context::{Error, ExecutionContext, ExecutionContextFactory};
use crate::driver::DbRow;
use crate::entity::exec::with_reserve_tx;
use crate::entity::EntityFacade;
use crate::notify::{self, TopicMessage, ENTITY_CACHE_INVALIDATE};
use crate::user::{now_millis, now_value, value_millis};

const MEMBER: &str = "moqui.server.ClusterMember";
const MESSAGE: &str = "moqui.server.ClusterMessage";
/// The base URL every `moqui_conf__cluster_member__transport=notify` member advertises. One post to it reaches all of them.
pub const NOTIFY_BASE_URL: &str = "pg-notify:";
/// Maximum serialized topic envelope, shared by every cluster transport.
pub const MAX_CLUSTER_BODY: usize = 16 * 1024 * 1024;
const MEMBER_COLUMNS: &[&str] = &[
    "instanceId",
    "clusterBaseUrl",
    "heartbeat",
    "sessionKeyHash",
    "certHash",
    "sshHostKeyHash",
    "binaryVersion",
    "edgeLinkUrl",
    "edgeMemberKey",
    "mailAddresses",
    "lanPin",
];
const DEFAULT_PORT: u16 = 8444;
const RETRIES: u32 = 3;
/// Waits between tries of one post: a busy peer answers 503 and is given a moment.
const RETRY_WAITS: [Duration; 2] = [Duration::from_millis(100), Duration::from_millis(500)];
/// Messages of topics other than the entity cache invalidation waiting for the sender thread. Past this one is dropped
/// and counted. Invalidations are bounded apart, so a burst of other topics does not push them out.
const OUTBOX_LIMIT: usize = 10_000;
/// The bytes of those that wait for one peer, and of the messages for it alone ([`send_to`]), less in tests. One message may always wait.
const PEER_BYTES: usize = if cfg!(test) { 1024 * 1024 } else { 4 * MAX_CLUSTER_BODY };
/// Entities with an invalidation waiting. Past this the waiting invalidations become one clear of every entity cache.
const INVALIDATION_ENTITIES: usize = 2_000;
/// Keys one waiting invalidation carries. Past this it invalidates the whole entity.
const KEYS_PER_ENTITY: usize = 100;
/// A peer whose post failed every try is skipped this long, so a peer that is down does not slow every message.
const PEER_BACKOFF: Duration = Duration::from_secs(5);
/// A member row with no heartbeat in this many liveness windows is deleted.
const DEAD_WINDOWS: i64 = 10;

/// How long a read that found no live peer is trusted. A member that joins is then seen at the next write after this,
/// rather than at the next heartbeat or liveness window: until then, writes here are not posted to it.
const EMPTY_PEERS_TRUSTED_MS: i64 = 250;

/// How long the sender thread waits for more before it ends. The next message starts another.
const SENDER_IDLE: Duration = Duration::from_secs(30);

/// One factory's cluster: its sender, its member id, and the queue its sender thread posts from. Kept with
/// [`ExecutionContextFactory::extension`], so two factories in one process fan out each to its own peers.
pub(crate) struct ClusterState {
    factory: Mutex<Weak<ExecutionContextFactory>>,
    /// This member's id, set by [`start`]. Empty before.
    instance_id: Mutex<String>,
    sender: Mutex<Option<Arc<dyn Sender>>>,
    no_sender_logged: AtomicBool,
    queue: Mutex<Queue>,
    ready: Condvar,
    peers: Mutex<PeerCache>,
    dropped: AtomicU64,
    /// Batches the sender thread has taken and not yet given to the peers, and recoveries that run (`membership::recover_apart`),
    /// so a test can wait for them.
    in_flight: AtomicUsize,
    loopback_warned: AtomicBool,
    /// Told when [`PeerCache::cluster`] changes ([`on_membership`]).
    membership: Mutex<Option<MembershipHook>>,
    /// `cluster-member@lone-check-seconds` was not a number of seconds at the last read, and that was logged.
    lone_setting_warned: AtomicBool,
    /// The reads of the member table begun, numbered so one applied after a later one is dropped
    /// (`membership::newest`).
    reads: AtomicU64,
    /// The last read of the member table failed, and that was logged: a database that is down is named once, not at
    /// every short check.
    read_failed_logged: AtomicBool,
    /// The member ids the last read left out and logged (`membership::read_peers`), so a row that stays is named once.
    left_out_warned: Mutex<Vec<String>>,
    /// How long a peer whose posts failed is skipped, in place of [`PEER_BACKOFF`], for tests ([`set_peer_backoff`]).
    peer_backoff: Mutex<Option<Duration>>,
    /// Held while [`refresh_member`] makes and writes this member's row, so two rewrites at once leave the newer.
    rewrite: Mutex<()>,
    /// The row [`start`] wrote, which the heartbeat writes again when peers deleted it.
    member: Mutex<Option<Member>>,
    /// The listener summary could not be written, and that was logged (`warn_summary_once`).
    summary_warned: AtomicBool,
    /// The heartbeat's interval instead of the scheduler's, for tests.
    #[cfg(test)]
    heartbeat_every: Mutex<Option<Duration>>,
    /// What waits for each peer of the fan-out, by its address ([`OUTBOX`]).
    outbox: lanes::Lanes<Outgoing>,
    /// The messages for one member each ([`send_to`]), and the addresses of the members.
    direct: lanes::Lanes<direct::Waiting>,
    member_urls: Mutex<HashMap<String, (String, Instant)>>,
    /// What waits for each member by its address, the newest of each key ([`send_latest`]), and their threads.
    latest: Mutex<latest::LatestQueues>,
    latest_ready: Condvar,
}

/// The messages waiting for the sender thread, and whether that thread is running.
#[derive(Default)]
struct Queue {
    messages: VecDeque<(&'static str, Arc<TopicMessage>)>,
    /// Where in `messages` each entity's invalidation is, so a later write to the entity joins it.
    invalidations: HashMap<String, usize>,
    /// Where in `messages` a clear of every entity cache is: it covers every invalidation queued after it.
    clear_all: Option<usize>,
    /// Messages of other topics in `messages`, against [`OUTBOX_LIMIT`].
    others: usize,
    /// A pass is wanted with nothing queued, to send the dirty peers their clear ([`request_resync`]).
    resync: bool,
    sending: bool,
}

/// The bounds of a [`Queue`]: [`OUTBOX_LIMIT`], [`INVALIDATION_ENTITIES`] and [`KEYS_PER_ENTITY`], smaller in tests.
#[derive(Clone, Copy)]
struct Limits {
    others: usize,
    entities: usize,
    keys: usize,
}

const LIMITS: Limits = Limits {
    others: OUTBOX_LIMIT,
    entities: INVALIDATION_ENTITIES,
    keys: KEYS_PER_ENTITY,
};

/// What [`Queue::push`] did with a message.
#[derive(Debug, PartialEq, Eq)]
enum Queued {
    /// A new message, or one joined to the invalidation of its entity or a waiting clear of every entity.
    Taken,
    /// Dropped: the queue holds [`Limits::others`] messages of other topics.
    Dropped,
}

impl Queue {
    /// Queue `message` (plans/archive/High-Level-Review.md HL-017). An entity cache invalidation joins the one waiting for its
    /// entity: that one then carries every key, in `primaryKeys`, up to `limits.keys`, and no key (the whole entity) past
    /// it or when a write had no usable key. A clear of every entity cache waiting covers it. With `limits.entities`
    /// entities waiting, the invalidations become one clear of every entity cache. Other topics are kept in order, up to
    /// `limits.others`.
    fn push(&mut self, topic: &'static str, message: impl Into<Arc<TopicMessage>>, limits: Limits) -> Queued {
        let mut message = message.into();
        if topic != ENTITY_CACHE_INVALIDATE {
            if self.others >= limits.others {
                return Queued::Dropped;
            }
            self.others += 1;
            self.messages.push_back((topic, message));
            return Queued::Taken;
        }
        if self.clear_all.is_some() {
            return Queued::Taken;
        }
        if is_clear_all(&message.body) {
            self.collapse(message);
            return Queued::Taken;
        }
        let name = entity_of(&message.body).to_string();
        if let Some(&at) = self.invalidations.get(&name) {
            if let Some((_, waiting)) = self.messages.get_mut(at) {
                join_keys(&mut Arc::make_mut(waiting).body, &message.body, limits.keys);
            }
            return Queued::Taken;
        }
        if self.invalidations.len() >= limits.entities {
            self.collapse(Arc::new(TopicMessage {
                origin_id: message.origin_id.clone(),
                message_id: message.message_id.clone(),
                body: serde_json::json!({ "clearAll": true }),
            }));
            return Queued::Taken;
        }
        whole_without_key(&mut Arc::make_mut(&mut message).body);
        self.invalidations.insert(name, self.messages.len());
        self.messages.push_back((topic, message));
        Queued::Taken
    }

    /// Put one clear of every entity cache, `all`, in the place of the waiting invalidations.
    fn collapse(&mut self, all: Arc<TopicMessage>) {
        self.messages.retain(|(topic, _)| *topic != ENTITY_CACHE_INVALIDATE);
        self.invalidations.clear();
        self.clear_all = Some(self.messages.len());
        self.messages.push_back((ENTITY_CACHE_INVALIDATE, all));
    }

    /// Everything waiting, in order, leaving the queue empty.
    fn take(&mut self) -> Vec<(&'static str, Arc<TopicMessage>)> {
        self.invalidations.clear();
        self.clear_all = None;
        self.others = 0;
        self.resync = false;
        self.messages.drain(..).collect()
    }
}

/// What waits for one peer of the fan-out.
#[derive(Default)]
struct Outgoing {
    queue: Queue,
    /// The bytes of its messages, but for the invalidations, which are bounded by their number.
    bytes: usize,
}

impl Outgoing {
    /// Queue `message`, of `size` bytes. False when the peer has too much waiting already: it does not take in what it is sent.
    fn push(&mut self, topic: &'static str, message: &Arc<TopicMessage>, size: usize) -> bool {
        let counts = topic != ENTITY_CACHE_INVALIDATE;
        if counts && self.bytes > 0 && self.bytes + size > PEER_BYTES {
            return false;
        }
        if self.queue.push(topic, Arc::clone(message), LIMITS) == Queued::Dropped {
            return false;
        }
        if counts {
            self.bytes += size;
        }
        true
    }
}

/// How the fan-out goes to each peer.
static OUTBOX: lanes::Way<Outgoing> = lanes::Way {
    name: "moqui-cluster-peer",
    lanes: |state| &state.outbox,
    post: post_to_peer,
    // it missed what the post had
    lost: |state, base_url| lock(&state.peers).mark_dirty(base_url),
};

/// The entity an invalidation body names; empty for none.
fn entity_of(body: &serde_json::Value) -> &str {
    body.get("entityName").and_then(serde_json::Value::as_str).unwrap_or("")
}

/// A body that clears every entity cache.
fn is_clear_all(body: &serde_json::Value) -> bool {
    body.get("clearAll").and_then(serde_json::Value::as_bool) == Some(true)
}

/// A body whose `primaryKey` is empty invalidates the whole entity: drop the key, so a later write does not narrow it.
fn whole_without_key(body: &mut serde_json::Value) {
    let Some(map) = body.as_object_mut() else {
        return;
    };
    let empty = map
        .get("primaryKey")
        .is_some_and(|key| key.as_object().is_none_or(serde_json::Map::is_empty));
    if empty {
        map.remove("primaryKey");
    }
}

/// Add the keys of `added` (its `primaryKey`, or each of its `primaryKeys`) to the waiting invalidation `waiting`: it
/// then lists its keys in `primaryKeys`. With no usable key, or past `cap` keys, it carries none and invalidates the
/// whole entity; a whole one stays whole.
fn join_keys(waiting: &mut serde_json::Value, added: &serde_json::Value, cap: usize) {
    let Some(map) = waiting.as_object_mut() else {
        return;
    };
    let Some(mut keys) = (match (map.remove("primaryKeys"), map.remove("primaryKey")) {
        (Some(serde_json::Value::Array(keys)), _) => Some(keys),
        (None, Some(key)) => Some(vec![key]),
        _ => None,
    }) else {
        return;
    };
    let added_keys: Vec<&serde_json::Value> = match added.get("primaryKeys").and_then(serde_json::Value::as_array) {
        Some(list) => list.iter().collect(),
        None => added.get("primaryKey").into_iter().collect(),
    };
    let usable = |key: &&serde_json::Value| key.as_object().is_some_and(|key| !key.is_empty());
    if added_keys.is_empty() || !added_keys.iter().all(usable) {
        return;
    }
    for key in added_keys {
        if keys.len() > cap {
            break;
        }
        if !keys.contains(key) {
            keys.push(key.clone());
        }
    }
    if keys.len() <= cap {
        map.insert("primaryKeys".to_string(), serde_json::Value::Array(keys));
    }
}

#[derive(Default)]
struct PeerCache {
    urls: Vec<String>,
    /// When the list was read, by the clock of `now_millis`; zero is never.
    read_at: i64,
    /// Peers to skip until the time given, after every try of a post failed.
    down_until: HashMap<String, Instant>,
    /// Peers that may have missed a message (plans/archive/High-Level-Review.md HL-018): a post that failed every try, a batch
    /// skipped while the peer was down, a message dropped from a full queue, or a return to the live set. Each gets a
    /// clear of every entity
    /// cache ahead of its next batch, and stays here until one is delivered; the heartbeat asks for that pass, so no
    /// write is needed. The value is the gap's number, so a gap found while a clear was on its way is not forgotten.
    dirty: HashMap<String, u64>,
    gaps: u64,
    /// A cluster is detected (plans/archive/Runtime-Config.md §3.5): from a read that finds a live peer until one that finds no
    /// other member's row left, which the heartbeats delete ten liveness windows after its last heartbeat
    /// (`membership::cluster_after`). A peer whose heartbeat falls behind for a while does not close the cluster port
    /// under it.
    cluster: bool,
    /// The number of the last read of the member table applied here (`membership::newest`).
    applied_read: u64,
}

impl PeerCache {
    fn mark_dirty(&mut self, base_url: &str) {
        self.gaps += 1;
        self.dirty.insert(base_url.to_string(), self.gaps);
    }
}

/// The entity facade's link to the cluster state of the factory that started it, for [`note_write`].
#[derive(Default)]
struct ClusterLink(Weak<ClusterState>);

impl ClusterState {
    fn new() -> Self {
        Self {
            factory: Mutex::new(Weak::new()),
            instance_id: Mutex::new(String::new()),
            sender: Mutex::new(None),
            no_sender_logged: AtomicBool::new(false),
            queue: Mutex::new(Queue::default()),
            ready: Condvar::new(),
            peers: Mutex::new(PeerCache::default()),
            dropped: AtomicU64::new(0),
            in_flight: AtomicUsize::new(0),
            loopback_warned: AtomicBool::new(false),
            membership: Mutex::new(None),
            lone_setting_warned: AtomicBool::new(false),
            reads: AtomicU64::new(0),
            read_failed_logged: AtomicBool::new(false),
            left_out_warned: Mutex::new(Vec::new()),
            peer_backoff: Mutex::new(None),
            rewrite: Mutex::new(()),
            member: Mutex::new(None),
            summary_warned: AtomicBool::new(false),
            #[cfg(test)]
            heartbeat_every: Mutex::new(None),
            outbox: lanes::Lanes::new(),
            direct: lanes::Lanes::new(),
            member_urls: Mutex::new(HashMap::new()),
            latest: Mutex::new(latest::LatestQueues::new()),
            latest_ready: Condvar::new(),
        }
    }

    fn of(factory: &ExecutionContextFactory) -> Arc<Self> {
        factory.extension(|_| Self::new())
    }

    fn instance_id(&self) -> String {
        lock(&self.instance_id).clone()
    }

    fn sender(&self) -> Option<Arc<dyn Sender>> {
        lock(&self.sender).clone()
    }
}

/// A delivered message or a permanent refusal that does not imply the peer is down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostOutcome {
    Accepted,
    Rejected(u16),
}

impl PostOutcome {
    /// Classify a transport's response without treating a refused message as a failed peer.
    pub fn from_status(status: u16) -> Result<Self, Error> {
        match status {
            200..=299 => Ok(Self::Accepted),
            400..=499 => Ok(Self::Rejected(status)),
            _ => Err(Error::new(format!("cluster peer returned {status}"))),
        }
    }
}

/// What a peer did with a batch from [`Sender::post_batch`]: the outcome of each of the first `outcomes.len()` messages,
/// in order, and, when not every message has one, why the rest were not applied (a transport failure or a busy peer),
/// so they are sent again, still in order.
#[derive(Debug)]
pub struct BatchOutcome {
    pub outcomes: Vec<PostOutcome>,
    pub failed: Option<Error>,
}

/// Posts topic messages to a peer. Errors represent retryable transport or server failures.
pub trait Sender: Send + Sync {
    /// `base_url` has no trailing slash. `topic` is the topic name, not a path.
    fn post(&self, base_url: &str, topic: &str, payload: &[u8]) -> Result<PostOutcome, Error>;

    /// Post `messages` (topic, payload) to one peer, in order, stopping at the first that fails retryably: those after it
    /// are not applied. This posts them one at a time; a transport that carries several in one exchange (gRPC) does so.
    fn post_batch(&self, base_url: &str, messages: &[(&str, &[u8])]) -> BatchOutcome {
        let mut outcomes = Vec::with_capacity(messages.len());
        for (topic, payload) in messages {
            match self.post(base_url, topic, payload) {
                Ok(outcome) => outcomes.push(outcome),
                Err(err) => {
                    return BatchOutcome {
                        outcomes,
                        failed: Some(err),
                    }
                }
            }
        }
        BatchOutcome { outcomes, failed: None }
    }
}

/// Replace `factory`'s sender. A later call replaces the previous one.
pub fn install_sender(factory: &ExecutionContextFactory, sender: Arc<dyn Sender>) {
    let state = ClusterState::of(factory);
    *lock(&state.sender) = Some(sender);
    state.no_sender_logged.store(false, Ordering::Relaxed);
}

/// This member's id once [`start`] has run for `factory`.
pub fn instance_id(factory: &ExecutionContextFactory) -> Option<String> {
    Some(ClusterState::of(factory).instance_id()).filter(|id| !id.is_empty())
}

/// Register this instance, check live peers, and link the entity facade to `factory`'s fan-out.
///
/// The host calls this after [`ExecutionContextFactory::set_entity`]. A second call refreshes the
/// member row and does not start another heartbeat thread.
///
/// # Errors
///
/// Returns an error when the entity facade is missing, the certificate pair does not match, or a
/// live peer's fingerprint differs.
pub fn start(factory: &Arc<ExecutionContextFactory>) -> Result<(), Error> {
    let facade = factory
        .entity()
        .ok_or_else(|| Error::new("the entity facade is not installed"))?;
    let instance_id = ensure_instance_id(factory)?;
    let fingerprints = configured_fingerprints().map_err(|err| {
        // the certificate is a stored secret by default: with a seal from before a new root key none of them opens, and
        // one a restored database holds from before is refused until an operator takes it
        crate::seal::keyring::ring()
            .and_then(|ring| {
                crate::seal::keyring::earlier_seal(&ring.keeper, &facade)
                    .or_else(|| crate::seal::secrets::refused(&ring.keeper, &facade, "cluster-member@tls-cert"))
                    .or_else(|| crate::seal::secrets::refused(&ring.keeper, &facade, "cluster-member@tls-key"))
            })
            .unwrap_or(err)
    })?;
    let base_url = cluster_base_url(factory)?;
    if notify_is_not_used(factory) {
        tracing::warn!(
            "cluster-member@transport is notify, and cluster-member@base-url {base_url} makes the other members use that \
             address and not Postgres NOTIFY: leave base-url empty for NOTIFY"
        );
    }
    reject_peer_mismatch(&facade, factory, &instance_id, &fingerprints)?;
    warn_ssh_key_mismatch(&facade, factory, &instance_id);
    crate::watch::share_hash_key(&facade);
    let member = Member {
        instance_id: instance_id.clone(),
        base_url,
        heartbeat: millis_value(db_now(&facade)),
        session_fp: fingerprints.session,
        cert_fp: fingerprints.cert,
        ssh_fp: env::get_prop_or_env(SSH_FINGERPRINT_PROPERTY),
        version: env!("CARGO_PKG_VERSION").to_string(),
        edge_link_url: crate::context::conf_env::setting(EDGE_LINK_URL_PROPERTY)
            .trim()
            .to_string(),
        edge_member_key: env::get_prop_or_env(EDGE_MEMBER_KEY_PROPERTY),
        mail_addresses: mail_addresses(),
        lan_pin: None,
    };
    write_member(&facade, &member)?;
    // a row a previous run of this member left says what its listeners did then: none until the first heartbeat
    // (plans/archive/Runtime-Config.md §3.6); a member table without the column is logged once and the start goes on
    if let Err(err) = write_summary(&facade, &instance_id, None) {
        warn_summary_once(&ClusterState::of(factory), &instance_id, &err);
    }
    if let Some(ring) = crate::seal::keyring::ring() {
        crate::seal::keyring::member_started(&ring.keeper, &facade, &instance_id);
    }
    let state = ClusterState::of(factory);
    *lock(&state.member) = Some(member);
    *lock(&state.factory) = Arc::downgrade(factory);
    lock(&state.instance_id).clone_from(&instance_id);
    // The member list is read again on the next send: this start may have joined a cluster or left one. A peer that
    // missed an invalidation still gets its clear.
    {
        let mut peers = lock(&state.peers);
        let dirty = std::mem::take(&mut peers.dirty);
        let (gaps, cluster, applied_read) = (peers.gaps, peers.cluster, peers.applied_read);
        *peers = PeerCache {
            dirty,
            gaps,
            cluster,
            applied_read,
            ..PeerCache::default()
        };
    }
    facade.with_slot(ClusterLink::default, |link| link.0 = Arc::downgrade(&state));
    // whether this member starts in a cluster, read once now that its row is written, so the cluster port opens in the
    // boot's pass before the server reports ready (plans/archive/Runtime-Config.md §3.5); the fan-out's list waits for the
    // first send as before
    membership::detect_cluster(&state, factory, &facade);
    install_heartbeat(factory);
    // what needs this member's id: the vault's lease registry (moqui-vault-server)
    crate::extension::cluster_started(factory);
    Ok(())
}

/// Wait until `factory`'s sender thread has posted everything queued, for tests.
#[cfg(all(test, feature = "cluster-tls"))]
pub(crate) fn wait_for_sends(factory: &ExecutionContextFactory, timeout: Duration) -> bool {
    let state = ClusterState::of(factory);
    let until = Instant::now() + timeout;
    while Instant::now() < until {
        let empty = {
            let queue = lock(&state.queue);
            queue.messages.is_empty() && !queue.resync
        };
        // in this order, as what is taken here goes there
        if empty && state.in_flight.load(Ordering::SeqCst) == 0 && state.outbox.is_idle() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

/// Clear the named entity's one-cache for `entity-cache-invalidate`, or hand a `listener-change` to this member's
/// listeners (`crate::listeners::receive`, which applies it on a thread of its own, plans/archive/Runtime-Config.md §3.6), then
/// publish `message` on this process's bus. It is not posted onward: only [`publish`] fans out.
///
/// A listener change is taken by the factory that received it, whose fan-out `facade` is linked to, not by a
/// subscriber of the process-wide bus, so two members in one process (the tests') each take only what reached it.
///
/// # Errors
///
/// Returns an error when `topic` is unknown, or the cache body has no entity name.
pub fn apply_remote(facade: &EntityFacade, topic: &str, message: &TopicMessage) -> Result<(), Error> {
    if topic == ENTITY_CACHE_INVALIDATE {
        apply_invalidation(facade, &message.body)?;
    } else if topic == notify::LISTENER_CHANGE {
        let factory = linked_state(facade)
            .and_then(|state| lock(&state.factory).upgrade())
            .or_else(|| ExecutionContext::with_current(|ec| Arc::clone(ec.factory())));
        match factory {
            Some(factory) => crate::listeners::receive(&factory, &message.body),
            None => tracing::error!("a listener change from the cluster was not applied: this member has no factory"),
        }
    } else if topic == notify::KEYRING_RELOAD {
        // another member rotated, promoted or refused a key: every key held here is read again (§3.4)
        crate::seal::keyring::reload_notice();
    } else if !notify::TOPICS.contains(&topic) {
        return Err(Error::new(format!("unknown topic {topic}")));
    }
    notify::publish(topic, message)
}

/// An `entity-cache-invalidate` body: `clearAll` clears every entity cache (a sender that may have lost invalidations,
/// plans/archive/High-Level-Review.md HL-018); `primaryKeys` evicts by each key (several writes joined, HL-017), `primaryKey` by
/// one; with no usable key the entity's caches go whole. A key that does not apply is logged and the others still are.
fn apply_invalidation(facade: &EntityFacade, body: &serde_json::Value) -> Result<(), Error> {
    if is_clear_all(body) {
        let factory = linked_state(facade)
            .and_then(|state| lock(&state.factory).upgrade())
            .or_else(|| ExecutionContext::with_current(|ec| Arc::clone(ec.factory())));
        return recover_missed(factory.as_deref(), facade);
    }
    let name = Some(entity_of(body))
        .filter(|name| !name.is_empty())
        .ok_or_else(|| Error::new("entity-cache-invalidate body has no entityName"))?;
    let key_of = |key: &serde_json::Value| -> Option<crate::entity::FieldMap> {
        key.as_object().filter(|keys| !keys.is_empty()).map(|keys| {
            keys.iter()
                .map(|(name, value)| (std::sync::Arc::from(name.as_str()), moqui_lib::json::from_json(value)))
                .collect()
        })
    };
    let keys: Vec<Option<crate::entity::FieldMap>> = match body.get("primaryKeys").and_then(serde_json::Value::as_array)
    {
        Some(keys) if !keys.is_empty() => keys.iter().map(key_of).collect(),
        // With the written row's key, only the cached finds it may have changed go.
        _ => vec![body.get("primaryKey").and_then(key_of)],
    };
    // Several keys go in one sweep of the entity's caches (plans/archive/High-Level-Review.md HL-002); a key that is not
    // usable clears the entity whole, which covers the others.
    let cleared = match keys.into_iter().collect::<Option<Vec<_>>>() {
        Some(keys) if keys.len() > 1 => crate::entity::cache::clear_keys_cache(facade, name, &keys),
        Some(keys) => crate::entity::cache::clear_one_cache(facade, name, keys.first()),
        None => crate::entity::cache::clear_one_cache(facade, name, None),
    };
    cleared.map_err(|err| {
        tracing::warn!("cluster invalidation of {name} failed: {err}");
        Error::from(err)
    })
}

/// What a member does when it may have missed cluster messages: a peer's clear of every entity cache (a gap in its
/// sends) or a transport that lost its connection. Every entity list cache is cleared, and the live sessions whose rows
/// are gone are retired, so a `session-end` lost in the gap does not leave an ended session served here
/// (plans/archive/High-Level-Review.md HL-018), and an edge cluster member's host table and what it built from the
/// replicated copies are made again (`crate::edge::cluster_state::recovered`). The other topics need nothing: see the module documentation. The session step
/// runs only with `factory`, and its failure is logged.
///
/// # Errors
///
/// When the entity caches cannot be cleared.
pub fn recover_missed(factory: Option<&ExecutionContextFactory>, facade: &EntityFacade) -> Result<(), Error> {
    // a keyring notice lost in the gap: the keys held here are read again (plans/archive/Sealed-Secrets.md §3.4)
    crate::seal::keyring::reload_notice();
    let cleared = crate::entity::cache::clear_all_list_caches(facade).map_err(Error::from);
    // and so may a change of a record a tab here shows
    facade.watches().all_changed();
    if let Some(factory) = factory {
        crate::watch::cluster::missed_some(factory);
        // an edge cluster member's host table and what it built from the replicated copies (plans/archive/Edge-Node2.md §4.6)
        crate::edge::cluster_state::recovered(factory, facade);
        match crate::user::session::retire_gone(factory) {
            Ok(0) => {}
            Ok(retired) => tracing::info!("cluster recovery: {retired} sessions ended on another server were retired"),
            Err(err) => tracing::error!("cluster recovery: the live sessions could not be checked: {err}"),
        }
    }
    cleared
}

/// Publish `message` on this process's bus, then queue it for the peers of the factory that started `facade`. A
/// message with no `message_id` is given one, as a peer refuses a post without it.
///
/// # Errors
///
/// Returns an error when `topic` is not a known topic, or when no id can be made for a message without one.
pub fn publish(facade: &EntityFacade, topic: &'static str, message: &TopicMessage) -> Result<(), Error> {
    let identified;
    let message = if message.message_id.is_empty() {
        identified = TopicMessage {
            message_id: crate::entity::uuid_v4().map_err(Error::from)?,
            ..message.clone()
        };
        &identified
    } else {
        message
    };
    notify::publish(topic, message)?;
    if let Some(state) = linked_state(facade) {
        fan_out(&state, topic, message);
    }
    Ok(())
}

/// Whether `facade`'s factory posts to cluster peers, whose sockets may have the users of a notification.
/// The members of this factory's cluster whose heartbeat is within the window, this one among them.
///
/// # Errors
///
/// When the member rows cannot be read.
pub fn live_member_count(factory: &ExecutionContextFactory, facade: &EntityFacade) -> Result<usize, Error> {
    let now = db_now(facade);
    let window = window_millis(factory);
    Ok(load_members(facade)?
        .iter()
        .filter(|member| is_live(member.heartbeat, now, window))
        .count())
}

/// The members of this factory's cluster live by their rows, as its fan-out takes them: a heartbeat within the window
/// and this member's own session key and certificate fingerprints ([`same_material`]), so the row of a member of another
/// cluster on the same database is none. This member is among them once it started.
fn live_cluster_members(factory: &ExecutionContextFactory, facade: &EntityFacade) -> Result<Vec<LoadedMember>, Error> {
    let now = db_now(facade);
    let window = window_millis(factory);
    let own = lock(&ClusterState::of(factory).member).clone();
    Ok(load_members(facade)?
        .into_iter()
        .filter(|member| is_live(member.heartbeat, now, window) && same_material(member, own.as_ref()))
        .collect())
}

/// How many members this factory's cluster has, live by their rows and of this member's material (another cluster's
/// rows on the same database are not counted), this one among them: those a change for every member is published to
/// (plans/archive/Runtime-Config.md §3.6).
///
/// # Errors
///
/// When the member rows cannot be read.
pub fn live_cluster_member_count(factory: &ExecutionContextFactory, facade: &EntityFacade) -> Result<usize, Error> {
    Ok(live_cluster_members(factory, facade)?.len())
}

/// Whether `instance_id` is a live member of this factory's own cluster: its heartbeat within the window and its row of
/// this member's material, so a member of another cluster on the same database is not one. What a member checks before
/// it takes a change made for every member (plans/archive/Runtime-Config.md §3.6).
///
/// # Errors
///
/// When the member rows cannot be read.
pub fn is_live_cluster_member(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    instance_id: &str,
) -> Result<bool, Error> {
    Ok(live_cluster_members(factory, facade)?
        .iter()
        .any(|member| member.instance_id == instance_id))
}

/// The instance ids of the other live members of `facade`'s cluster (live by their rows and of this member's material),
/// which a keyring rotation waits for (plans/archive/Sealed-Secrets.md §3.4). None with no cluster; when the rows cannot be
/// read, none, logged.
pub fn live_peer_ids(facade: &EntityFacade) -> Vec<String> {
    live_peers(facade).unwrap_or_else(|err| {
        tracing::warn!(error = %err, "the live cluster members were not read");
        Vec::new()
    })
}

/// [`live_peer_ids`], with an error when this member is linked to a cluster and its members cannot be read: for a check
/// that must fail closed (`rotate-root`, plans/archive/Sealed-Secrets.md §3.3). Empty with no cluster.
///
/// # Errors
///
/// The member rows cannot be read, or the factory of the linked cluster is gone.
pub fn live_peers(facade: &EntityFacade) -> Result<Vec<String>, Error> {
    let Some(state) = linked_state(facade) else {
        return Ok(Vec::new());
    };
    let Some(factory) = lock(&state.factory).upgrade() else {
        return Err(Error::new("the cluster's factory is gone"));
    };
    let own = state.instance_id();
    Ok(live_cluster_members(&factory, facade)?
        .into_iter()
        .map(|member| member.instance_id)
        .filter(|id| *id != own)
        .collect())
}

/// Whether this factory's cluster has other live members, as the heartbeat last read them (in memory, no database read).
pub fn has_live_peers(factory: &ExecutionContextFactory) -> bool {
    !lock(&ClusterState::of(factory).peers).urls.is_empty()
}

/// The addresses of those members, as the heartbeat last read them; one for all that listen on Postgres `NOTIFY`.
pub(crate) fn peer_addresses(factory: &ExecutionContextFactory) -> Vec<String> {
    lock(&ClusterState::of(factory).peers).urls.clone()
}

/// Whether `instance_id` is a live member of this factory's cluster (its heartbeat within the window): an edge node
/// that names a member's id is refused (plans/archive/Edge-Node.md §5.4).
///
/// # Errors
///
/// When the member rows cannot be read.
pub fn is_live_member(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    instance_id: &str,
) -> Result<bool, Error> {
    let now = db_now(facade);
    let window = window_millis(factory);
    Ok(load_members(facade)?
        .iter()
        .any(|member| member.instance_id == instance_id && is_live(member.heartbeat, now, window)))
}

/// This member's id in the cluster `facade`'s factory started, none when it started none.
pub fn member_id(facade: &EntityFacade) -> Option<String> {
    linked_state(facade)
        .map(|state| state.instance_id())
        .filter(|id| !id.is_empty())
}

/// Milliseconds since the last heartbeat of member `instance_id` by the database's clock, once it is no longer live;
/// none while it is, or when `facade` is in no cluster. A dead member's row is deleted after [`DEAD_WINDOWS`] windows,
/// so one with no row has been gone for at least that long.
///
/// # Errors
///
/// When the member rows cannot be read.
pub fn member_gone_millis(facade: &EntityFacade, instance_id: &str) -> Result<Option<i64>, Error> {
    let Some(factory) = linked_state(facade).and_then(|state| lock(&state.factory).upgrade()) else {
        return Ok(None);
    };
    let (now, window) = (db_now(facade), window_millis(&factory));
    let row = load_members(facade)?
        .into_iter()
        .find(|member| member.instance_id == instance_id);
    Ok(match row {
        Some(member) if is_live(member.heartbeat, now, window) => None,
        Some(LoadedMember {
            heartbeat: Some(stamp), ..
        }) => Some(now.saturating_sub(stamp).max(0)),
        _ => Some(window.saturating_mul(DEAD_WINDOWS)),
    })
}

/// One member of this factory's cluster as an edge node is told it (plans/archive/Edge-Node2.md §4.4): its id, how long ago
/// its heartbeat was written by the database's clock, whether that is within the liveness window, and its version.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemberReport {
    pub instance_id: String,
    pub heartbeat_age_ms: u64,
    pub live: bool,
    pub version: String,
    /// Where a local node dials it, on a member of an edge cluster (`edge@link-url`, plans/archive/Edge-Node2.md §4.6).
    pub edge_link_url: String,
    /// The fingerprint of its own edge link key (`runtime/db/edge_member_key`), which a linked member tells its edge
    /// node with its cluster's list, so the edge node admits that id only with that key (SEC-CLU-81). Empty before it
    /// has one.
    pub edge_member_key: String,
    /// The addresses its mail leaves from ([`mail_addresses`]), on a member of an edge cluster: the mail of the edge
    /// node's local nodes leaves from any live member, so their SPF records name each one's (plans/archive/Edge-Node2.md E19).
    pub mail_addresses: String,
}

/// The members of this factory's cluster from their rows, live or not, in id order.
///
/// # Errors
///
/// When the member rows cannot be read.
pub fn member_report(factory: &ExecutionContextFactory, facade: &EntityFacade) -> Result<Vec<MemberReport>, Error> {
    let now = db_now(facade);
    let window = window_millis(factory);
    let mut members: Vec<MemberReport> = load_members(facade)?
        .into_iter()
        .map(|member| MemberReport {
            heartbeat_age_ms: member
                .heartbeat
                .map_or(u64::MAX, |stamp| u64::try_from(now.saturating_sub(stamp)).unwrap_or(0)),
            live: is_live(member.heartbeat, now, window),
            instance_id: member.instance_id,
            version: member.version,
            edge_link_url: member.edge_link_url,
            edge_member_key: member.edge_member_key,
            mail_addresses: member.mail_addresses,
        })
        .collect();
    members.sort_by(|left, right| left.instance_id.cmp(&right.instance_id));
    Ok(members)
}

pub fn is_linked(facade: &EntityFacade) -> bool {
    linked_state(facade).is_some()
}

/// The id of the member whose fan-out `facade` is linked to, once it started.
pub(crate) fn linked_instance_id(facade: &EntityFacade) -> Option<String> {
    linked_state(facade)
        .map(|state| state.instance_id())
        .filter(|id| !id.is_empty())
}

fn linked_state(facade: &EntityFacade) -> Option<Arc<ClusterState>> {
    facade.with_slot_read(ClusterLink::default, |link| link.0.upgrade())
}

/// Publish a cache invalidation after the local clear. An open transaction waits for commit.
pub(crate) fn note_write(
    facade: &EntityFacade,
    entity_name: &str,
    pk_fields: &[String],
    values: &crate::entity::FieldMap,
) -> Result<(), Error> {
    note_invalidation(facade, entity_name, || {
        invalidation_body(entity_name, pk_fields, values)
    })
}

/// [`note_write`] for the rows one statement wrote, by their keys (a bulk delete's chunk, plans/archive/High-Level-Review.md
/// HL-033): one invalidation that lists every key in `primaryKeys`, or past [`KEYS_PER_ENTITY`] keys none, which
/// invalidates the whole entity, as a waiting invalidation joined past that many does.
pub(crate) fn note_writes(
    facade: &EntityFacade,
    entity_name: &str,
    pk_fields: &[String],
    keys: &[Arc<crate::entity::FieldMap>],
) -> Result<(), Error> {
    if keys.is_empty() {
        return Ok(());
    }
    note_invalidation(facade, entity_name, || {
        keys_body(entity_name, pk_fields, keys, LIMITS.keys)
    })
}

/// The invalidation body of the rows `keys`: each key in `primaryKeys`, or none (the whole entity) past `cap` keys or
/// for a key with no usable field.
fn keys_body(
    entity_name: &str,
    pk_fields: &[String],
    keys: &[Arc<crate::entity::FieldMap>],
    cap: usize,
) -> serde_json::Value {
    let whole = || serde_json::json!({ "entityName": entity_name });
    let mut listed = Vec::with_capacity(keys.len().min(cap));
    for key in keys {
        let mut body = invalidation_body(entity_name, pk_fields, key);
        let Some(key) = body
            .get_mut("primaryKey")
            .map(serde_json::Value::take)
            .filter(|key| key.as_object().is_some_and(|key| !key.is_empty()))
        else {
            return whole();
        };
        if !listed.contains(&key) {
            if listed.len() >= cap {
                return whole();
            }
            listed.push(key);
        }
    }
    serde_json::json!({ "entityName": entity_name, "primaryKeys": listed })
}

/// Publish the invalidation `body` gives, after commit when a transaction is open.
fn note_invalidation(
    facade: &EntityFacade,
    entity_name: &str,
    body: impl FnOnce() -> serde_json::Value,
) -> Result<(), Error> {
    // No member caches what this entity's writes change (`cache="never"` and in no cacheable view): the peers are not
    // told (plans/archive/High-Level-Review.md HL-017), though a local listener still is.
    let to_peers = is_linked(facade)
        && (crate::user::is_authz_entity(entity_name) || crate::entity::cache::peers_may_cache(facade, entity_name));
    // No peer and no local listener: there is no one to tell, so the message (a UUID and a JSON body) is not built.
    if !to_peers && !notify::has_listeners(ENTITY_CACHE_INVALIDATE) {
        return Ok(());
    }
    let message = TopicMessage {
        origin_id: notify::origin_id().to_string(),
        message_id: crate::entity::uuid_v4().map_err(Error::from)?,
        body: body(),
    };
    let tx = facade.transactions_for(entity_name).map_err(Error::from)?;
    if tx.in_transaction() {
        let facade = facade.clone();
        tx.on_commit(move || {
            if let Err(err) = publish_invalidation(&facade, &message, to_peers) {
                tracing::warn!("cluster cache publish failed: {err}");
            }
        })
        .map_err(Error::from)?;
        return Ok(());
    }
    publish_invalidation(facade, &message, to_peers)
}

fn publish_invalidation(facade: &EntityFacade, message: &TopicMessage, to_peers: bool) -> Result<(), Error> {
    if to_peers {
        publish(facade, ENTITY_CACHE_INVALIDATE, message)
    } else {
        notify::publish(ENTITY_CACHE_INVALIDATE, message)
    }
}

/// One self-signed pair. Both values are standard base64 of DER, one line each.
#[cfg(feature = "cluster-tls")]
pub(crate) fn generate_cert_pair() -> Result<(String, String), Error> {
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(cert_err)?;
    let mut params = rcgen::CertificateParams::new(vec!["moqui-cluster".to_string()]).map_err(cert_err)?;
    let mut name = rcgen::DistinguishedName::new();
    name.push(rcgen::DnType::CommonName, "moqui-cluster");
    params.distinguished_name = name;
    let today = jiff::Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
    let until = today
        .checked_add(jiff::Span::new().years(10))
        .map_err(|err| Error::new(format!("could not generate cluster tls material: {err}")))?;
    params.not_before = rcgen::date_time_ymd(ymd_year(today), ymd_month(today), ymd_day(today));
    params.not_after = rcgen::date_time_ymd(ymd_year(until), ymd_month(until), ymd_day(until));
    let cert = params.self_signed(&key).map_err(cert_err)?;
    let cert_b64 = STANDARD.encode(cert.der());
    let key_b64 = STANDARD.encode(key.serialized_der());
    Ok((cert_b64, key_b64))
}

#[cfg(feature = "cluster-tls")]
fn ymd_year(date: jiff::civil::Date) -> i32 {
    i32::from(date.year())
}

#[cfg(feature = "cluster-tls")]
fn ymd_month(date: jiff::civil::Date) -> u8 {
    u8::try_from(date.month()).unwrap_or(1)
}

#[cfg(feature = "cluster-tls")]
fn ymd_day(date: jiff::civil::Date) -> u8 {
    u8::try_from(date.day()).unwrap_or(1)
}

#[cfg(feature = "cluster-tls")]
fn cert_err(err: impl std::fmt::Display) -> Error {
    Error::new(format!("could not generate cluster tls material: {err}"))
}

struct Fingerprints {
    session: String,
    cert: String,
}

#[derive(Clone)]
struct Member {
    instance_id: String,
    base_url: String,
    heartbeat: Value,
    session_fp: String,
    cert_fp: String,
    /// This member's SSH host key, which a peer pins for the `ssh://` cluster channel. Empty without one.
    ssh_fp: String,
    /// The moqui binary's version, which an edge node reports its pool's members with (plans/archive/Edge-Node2.md §4.4).
    version: String,
    /// Where a local node dials this member of an edge cluster (`edge@link-url`, plans/archive/Edge-Node2.md §4.6), read at
    /// start as `cluster-member@base-url` is. Empty on any other node.
    edge_link_url: String,
    /// The fingerprint of this member's own edge link key ([`EDGE_MEMBER_KEY_PROPERTY`]); empty before the host has it.
    edge_member_key: String,
    /// The addresses this member's mail leaves from ([`mail_addresses`]), read at start as `edge@link-url` is.
    mail_addresses: String,
    /// The pin of the key this member presents to the apps on a local address, empty with its LAN path off; none until
    /// the host said ([`set_lan_pin`]), and the row then keeps what it has.
    lan_pin: Option<String>,
}

/// The property that names where a local node dials this member of an edge cluster (plans/archive/Edge-Node2.md §4.6).
pub const EDGE_LINK_URL_PROPERTY: &str = "edge@link-url";

/// The setting of the addresses this node's mail leaves from, which a member's row publishes for its edge node's offer
/// (plans/archive/Edge-Node2.md E19); empty for [`PUBLIC_ADDRESSES_SETTING`].
pub const MAIL_ADDRESSES_SETTING: &str = "edge@mail-addresses";
/// The setting of this node's public addresses, which its host names' A and AAAA records name (behind a front node in
/// the full stack, the front's).
pub const PUBLIC_ADDRESSES_SETTING: &str = "edge@public-addresses";

/// The addresses this node's mail leaves from, as their setting writes them: `edge@mail-addresses`, else
/// `edge@public-addresses`.
#[must_use]
pub fn mail_addresses() -> String {
    match crate::context::conf_env::setting(MAIL_ADDRESSES_SETTING) {
        addresses if !addresses.is_empty() => addresses,
        _ => crate::context::conf_env::setting(PUBLIC_ADDRESSES_SETTING),
    }
}

/// The process property the host sets to the fingerprint of this instance's own edge link key
/// (`runtime/db/edge_member_key`), which its member row publishes (SEC-CLU-81).
pub const EDGE_MEMBER_KEY_PROPERTY: &str = "cluster_edge_member_key_fingerprint";

/// Publish `fingerprint`, this instance's own edge link key, on its member row: the host calls it when it has the key,
/// before or after the member registered. A row that cannot be written is logged; the next registration writes it.
pub fn set_edge_member_key(factory: &ExecutionContextFactory, fingerprint: &str) {
    moqui_lib::env::set_property(EDGE_MEMBER_KEY_PROPERTY, fingerprint);
    let state = ClusterState::of(factory);
    let member = {
        let mut kept = lock(&state.member);
        let Some(member) = kept.as_mut() else {
            return;
        };
        if member.edge_member_key == fingerprint {
            return;
        }
        fingerprint.clone_into(&mut member.edge_member_key);
        member.clone()
    };
    let Some(facade) = factory.entity() else {
        return;
    };
    if let Err(err) = write_member(&facade, &member) {
        tracing::error!(
            "cluster member {}: its edge member key was not published: {err}",
            member.instance_id
        );
    }
}

/// Publish `pin`, the SHA-256 of the key this member presents to the apps on a local address (hex; empty with its LAN
/// path off), on its member row, for the list of pins the client config gives an app ([`lan_pins`]). The host calls it
/// once its LAN path started or stayed off. A row that cannot be written is logged; the next registration writes it.
pub fn set_lan_pin(factory: &ExecutionContextFactory, pin: &str) {
    let state = ClusterState::of(factory);
    // one rewrite at a time, as [`refresh_member`]'s
    let _one = lock(&state.rewrite);
    let member = {
        let mut kept = lock(&state.member);
        let Some(member) = kept.as_mut() else {
            return;
        };
        if member.lan_pin.as_deref() == Some(pin) {
            return;
        }
        member.lan_pin = Some(pin.to_string());
        member.clone()
    };
    let Some(facade) = factory.entity() else {
        return;
    };
    // the database's clock, as the heartbeat writes it
    let member = Member {
        heartbeat: millis_value(db_now(&facade)),
        ..member
    };
    if let Err(err) = write_member(&facade, &member) {
        tracing::error!(
            "cluster member {}: the pin of its LAN path was not published: {err}",
            member.instance_id
        );
    }
}

/// The pins of the keys the members of this factory's cluster present to the apps on a local address, each once, by
/// their rows. A member that is starting again, or whose heartbeat fell behind, still counts: its row goes only
/// [`DEAD_WINDOWS`] liveness windows after its last heartbeat.
///
/// # Errors
///
/// When the member rows cannot be read.
pub fn lan_pins(factory: &ExecutionContextFactory, facade: &EntityFacade) -> Result<Vec<String>, Error> {
    let own = lock(&ClusterState::of(factory).member).clone();
    let mut pins: Vec<String> = Vec::new();
    for member in load_members(facade)? {
        if same_material(&member, own.as_ref()) && !member.lan_pin.is_empty() && !pins.contains(&member.lan_pin) {
            pins.push(member.lan_pin);
        }
    }
    Ok(pins)
}

/// Write this member's row again with its base URL and SSH host key as they are now: the host calls it after its SSH
/// server starts or binds again while the server runs (plans/archive/Runtime-Config.md §3.4), since with `transport="ssh"` the
/// base URL defaults to that server's address ([`SSH_ADDRESS_PROPERTY`]) and peers pin its host key
/// ([`SSH_FINGERPRINT_PROPERTY`]), and after its cluster port starts (§3.5), whose port the default base URL names.
/// Nothing before [`start`] has written the row, which reads them itself; nothing when neither changed. A base URL that
/// cannot be made, or a row that cannot be written, is logged and the row keeps what it had.
pub fn refresh_member(factory: &ExecutionContextFactory) {
    let state = ClusterState::of(factory);
    let Some(facade) = factory.entity() else {
        return;
    };
    // one rewrite at a time, each making the row from what is current as it runs, so the last one leaves the newest
    let _one = lock(&state.rewrite);
    let base_url = cluster_base_url(factory);
    let ssh_fp = env::get_prop_or_env(SSH_FINGERPRINT_PROPERTY);
    let mut member = {
        let mut kept = lock(&state.member);
        let Some(member) = kept.as_mut() else {
            return;
        };
        let base_url = match base_url {
            Ok(base_url) => base_url,
            Err(err) => {
                tracing::warn!(
                    "cluster member {}: its row keeps the base URL {}: {err}",
                    member.instance_id,
                    member.base_url
                );
                member.base_url.clone()
            }
        };
        if member.base_url == base_url && member.ssh_fp == ssh_fp {
            return;
        }
        member.base_url = base_url;
        member.ssh_fp = ssh_fp;
        member.clone()
    };
    // the database's clock, as the heartbeat writes it; the database is not read under the lock
    member.heartbeat = millis_value(db_now(&facade));
    match write_member(&facade, &member) {
        Ok(()) => tracing::info!(
            "cluster member {}: its row now names {} and its SSH host key {}",
            member.instance_id,
            member.base_url,
            if member.ssh_fp.is_empty() {
                "(none)"
            } else {
                member.ssh_fp.as_str()
            }
        ),
        Err(err) => tracing::error!(
            "cluster member {}: its new base URL or SSH host key was not written: {err}",
            member.instance_id
        ),
    }
}

/// The conf's `instance` `id` when it is set, else the id in `runtime/db/instance_id`, else a new one written there. It is not
/// written to `runtime/.env`, which `plans/archive/Cluster.md` says to copy between members: two members with one id would
/// each take the other's member row for its own.
/// Nor is it set as a property, which another factory in this process would then take for its own.
fn ensure_instance_id(factory: &ExecutionContextFactory) -> Result<String, Error> {
    let current = crate::context::conf_env::setting_on(factory, crate::context::conf_env::INSTANCE_ID);
    if !current.is_empty() {
        return Ok(current);
    }
    let file = factory.runtime_dir().join("db").join("instance_id");
    if let Ok(text) = std::fs::read_to_string(&file) {
        let kept = text.trim().to_string();
        if !kept.is_empty() {
            return Ok(kept);
        }
    }
    let id = crate::entity::uuid_v4().map_err(Error::from)?;
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| Error::new(format!("could not make {}: {err}", parent.display())))?;
    }
    std::fs::write(&file, format!("{id}\n"))
        .map_err(|err| Error::new(format!("could not write {}: {err}", file.display())))?;
    Ok(id)
}

/// What every member must share: its session keys and its cluster certificate. With a keyring (a seal), the session
/// keys are the keyring's `session` versions, which members share when their seals hold one keyring (§3.4), so the
/// fingerprint is the keyring's id; with none, the conf's `session-config@cookie-key`.
fn configured_fingerprints() -> Result<Fingerprints, Error> {
    let session = match crate::seal::keyring::ring() {
        Some(ring) => {
            let keyring = ring.keeper.keyring()?;
            sha256_hex(format!("moqui keyring {}", keyring.id).as_bytes())
        }
        None => {
            let session_key = crate::context::conf_env::setting(crate::user::session::COOKIE_KEY);
            if session_key.is_empty() || session_key.ends_with("CHANGEME") {
                return Err(Error::new(
                    "the session cookie key (session-config cookie-key) is not configured",
                ));
            }
            sha256_hex(session_key.as_bytes())
        }
    };
    let cert_b64 = require_configured("cluster-member@tls-cert")?;
    let _key = require_configured("cluster-member@tls-key")?;
    let der = decode_der("cluster-member@tls-cert", &cert_b64)?;
    Ok(Fingerprints {
        session,
        cert: sha256_hex(&der),
    })
}

fn require_configured(name: &str) -> Result<String, Error> {
    let value = crate::context::conf_env::setting(name);
    if value.is_empty() || value.ends_with("CHANGEME") {
        return Err(Error::new(format!("{name} is not configured")));
    }
    Ok(value)
}

fn decode_der(name: &str, text: &str) -> Result<Vec<u8>, Error> {
    STANDARD
        .decode(text.trim())
        .map_err(|_| Error::new(format!("{name} is not base64 der")))
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex_encode(&Sha256::digest(bytes))
}

/// The property the host sets to this member's SSH host key fingerprint, for the member row.
pub const SSH_FINGERPRINT_PROPERTY: &str = "cluster_ssh_host_key_fingerprint";
/// The property the host sets to the address its SSH server bound, for the default `ssh://` base URL.
pub const SSH_ADDRESS_PROPERTY: &str = "cluster_ssh_address";

/// How peers reach this member: `cluster-member@base-url`, else by its transport: `pg-notify:`, its SSH server's
/// address, or its cluster port on 127.0.0.1 (one host only) by `factory`'s running conf, so a port changed while the
/// server runs is the one a rewrite of the row names ([`refresh_member`]).
fn cluster_base_url(factory: &ExecutionContextFactory) -> Result<String, Error> {
    let configured = crate::context::conf_env::setting("cluster-member@base-url");
    let url = if !configured.is_empty() {
        configured
    } else if crate::context::conf_env::setting("cluster-member@transport") == "notify" {
        NOTIFY_BASE_URL.to_string()
    } else if crate::context::conf_env::setting("cluster-member@transport") == "ssh" {
        let address = env::get_prop_or_env(SSH_ADDRESS_PROPERTY);
        if address.is_empty() {
            return Err(Error::new(
                "cluster-member@transport is ssh but the SSH server is not listening; set ssh-server@enabled=\"true\"",
            ));
        }
        format!("ssh://{address}")
    } else {
        format!("https://127.0.0.1:{}", cluster_port(factory)?)
    };
    Ok(trim_base(&url))
}

/// Whether the other members reach this one over Postgres NOTIFY: by the address its row has, which a
/// `cluster-member@base-url` set beside the transport `notify` makes another.
pub(crate) fn reached_by_notify(factory: &ExecutionContextFactory) -> bool {
    cluster_base_url(factory).is_ok_and(|url| url.starts_with(NOTIFY_BASE_URL))
}

/// Whether what is sent to the members at `addresses` is read by members alone and is stored nowhere on its way: over TLS with
/// the cluster's certificate at both ends, or over SSH, where each end of a channel proves that it has the cluster's key.
pub(crate) fn is_private_way(addresses: &[String]) -> bool {
    let is_private = |url: &String| url.starts_with("https://") || url.starts_with("ssh://");
    addresses.iter().all(is_private)
}

/// Whether a `cluster-member@base-url` keeps the members from the transport `notify`, which is set.
fn notify_is_not_used(factory: &ExecutionContextFactory) -> bool {
    crate::context::conf_env::setting("cluster-member@transport") == "notify" && !reached_by_notify(factory)
}

fn cluster_port(factory: &ExecutionContextFactory) -> Result<u16, Error> {
    let raw = factory
        .conf_value("cluster-member@https-port")
        .map(|found| found.value.trim().to_string())
        .unwrap_or_default();
    if raw.is_empty() {
        return Ok(DEFAULT_PORT);
    }
    raw.parse()
        .map_err(|_| Error::new("cluster-member@https-port is not a port"))
}

fn trim_base(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

fn window_millis(factory: &ExecutionContextFactory) -> i64 {
    let millis = i64::try_from(factory.service_pools().check_interval().as_millis()).unwrap_or(60_000);
    millis.saturating_mul(3)
}

/// Whether a heartbeat at `stamp` is live at `now` (both by the database's clock): within `window` before now, and not
/// more than a window after it, so a row with a heartbeat set in the future is not a member for ever (SEC-CLU-89).
fn is_live(heartbeat: Option<i64>, now: i64, window: i64) -> bool {
    let Some(stamp) = heartbeat else {
        return false;
    };
    now.saturating_sub(stamp) <= window && stamp.saturating_sub(now) <= window
}

fn reject_peer_mismatch(
    facade: &EntityFacade,
    factory: &ExecutionContextFactory,
    instance_id: &str,
    fingerprints: &Fingerprints,
) -> Result<(), Error> {
    let now = db_now(facade);
    let window = window_millis(factory);
    for member in load_members(facade)? {
        if member.instance_id == instance_id || !is_live(member.heartbeat, now, window) {
            continue;
        }
        if member.session_fp != fingerprints.session {
            return Err(Error::new(
                "this member's keyring (seal.json, start it from the cluster's recovery bundle), or with no seal its \
                 session cookie key (session-config cookie-key), does not match a live cluster member",
            ));
        }
        if member.cert_fp != fingerprints.cert {
            return Err(Error::new(
                "cluster-member@tls-cert does not match a live cluster member",
            ));
        }
    }
    Ok(())
}

/// Warn when a live member's SSH host key is another than this member's. Behind one name (a load balancer, an edge
/// node's pool and its SSH tunnel) a client may reach any member, and after a failover another one, so the members
/// share `ssh-server@host-key`, as they share `git-server@lfs-token-key` (which no member row shows): with another key a client is
/// told the host key changed. Only a warning: a cluster whose members are reached each by its own name may keep its own.
fn warn_ssh_key_mismatch(facade: &EntityFacade, factory: &ExecutionContextFactory, instance_id: &str) {
    let ours = env::get_prop_or_env(SSH_FINGERPRINT_PROPERTY);
    let Ok(members) = load_members(facade) else {
        return;
    };
    let others = ssh_key_differs(&members, instance_id, &ours, db_now(facade), window_millis(factory));
    if !others.is_empty() {
        tracing::warn!(
            "ssh-server@host-key differs from the live cluster members {}: behind a load balancer or an edge node's pool \
             a git client reaching another member is told the host key changed; give every member the same \
             ssh-server@host-key (and git-server@lfs-token-key)",
            others.join(", ")
        );
    }
}

/// The live members other than `instance_id` whose SSH host key fingerprint is set and is not `ours`; none while
/// `ours` is empty (no SSH server here).
fn ssh_key_differs(members: &[LoadedMember], instance_id: &str, ours: &str, now: i64, window: i64) -> Vec<String> {
    if ours.is_empty() {
        return Vec::new();
    }
    members
        .iter()
        .filter(|member| member.instance_id != instance_id && is_live(member.heartbeat, now, window))
        .filter(|member| !member.ssh_fp.is_empty() && member.ssh_fp != ours)
        .map(|member| member.instance_id.clone())
        .collect()
}

/// Start the heartbeat thread: [`heartbeat`] every scheduler interval, and between, a short check every
/// `cluster-member@lone-check-seconds` (`membership::short_check`, plans/archive/Runtime-Config.md §3.5), which reads the member
/// table while this member is alone under `cluster-member@listen="auto"` and sends a peer marked as having missed
/// messages its clear, and else does nothing. It runs on a thread of its own, not as a scheduler hook, so a long job pass or maintenance hook does not hold it past the liveness
/// window and drop this member out of its peers' fan-out (`plans/archive/High-Level-Review.md` HL-020). Pools with no
/// threads (inline, idle) run no scheduler, so they get no heartbeat, as before.
fn install_heartbeat(factory: &Arc<ExecutionContextFactory>) {
    if !factory.service_pools().is_threaded() || factory.cluster_heartbeat.swap(true, Ordering::AcqRel) {
        return;
    }
    let weak = Arc::downgrade(factory);
    let spawned = factory.spawn_background("moqui-cluster-heartbeat", move || {
        // when the next heartbeat is due; the intervals are read again on each pass, so a change applies from the next
        let mut beat_at: Option<Instant> = None;
        loop {
            let (every, short, in_cluster) = match weak.upgrade() {
                Some(factory) => (
                    heartbeat_interval(&factory),
                    membership::wake_every(&factory),
                    cluster_detected(&factory),
                ),
                None => return,
            };
            let now = Instant::now();
            // an interval too long to add to now is taken as a day
            let due = *beat_at.get_or_insert_with(|| {
                now.checked_add(every)
                    .or_else(|| now.checked_add(Duration::from_secs(24 * 60 * 60)))
                    .unwrap_or(now)
            });
            let wait = membership::next_wake(due.saturating_duration_since(now), short);
            let Some((factory, stood)) = ExecutionContextFactory::sleep_and_watch(&weak, wait, membership::STOOD_STILL)
            else {
                return;
            };
            membership::after_sleep(&ClusterState::of(&factory), in_cluster, stood);
            let context = factory.new_context();
            let _entered = context.enter();
            if Instant::now() >= due {
                beat_at = None;
                heartbeat(&factory);
            } else {
                membership::short_check(&factory);
            }
        }
    });
    if let Err(err) = spawned {
        factory.cluster_heartbeat.store(false, Ordering::Release);
        tracing::error!("the cluster heartbeat did not start: {err}");
    }
}

fn heartbeat_interval(factory: &ExecutionContextFactory) -> Duration {
    #[cfg(test)]
    if let Some(every) = *lock(&ClusterState::of(factory).heartbeat_every) {
        return every;
    }
    factory.service_pools().check_interval()
}

/// One heartbeat: move this member's heartbeat, or write its row again when peers deleted it as dead; delete members
/// dead for [`DEAD_WINDOWS`] windows; and read the live peers again. A step that fails is logged and the next still runs.
/// The heartbeat thread runs it every scheduler interval; a test can run it at once.
pub fn heartbeat(factory: &ExecutionContextFactory) {
    let Some(facade) = factory.entity() else {
        tracing::warn!("cluster heartbeat has no entity facade");
        return;
    };
    let state = ClusterState::of(factory);
    let instance_id = state.instance_id();
    if instance_id.is_empty() {
        return;
    }
    // The database's clock, so members whose clocks differ still see each other as live.
    let now = db_now(&facade);
    // what its listeners are doing, from the registry's published snapshot (no port is probed), written in the update
    // the heartbeat makes anyway, so a member that missed a change is seen on System Home (plans/archive/Runtime-Config.md
    // §3.6); a rewrite of the row leaves the column alone. A member table without the column (a datasource that adds
    // none) is logged once, and the heartbeat goes on without it.
    let summary = crate::listeners::summary(factory);
    let touched = match touch_member(&facade, &instance_id, now, summary.as_deref()) {
        Err(err) if summary.is_some() => {
            warn_summary_once(&state, &instance_id, &err);
            touch_member(&facade, &instance_id, now, None)
        }
        touched => touched,
    };
    match touched {
        Ok(0) => {
            rejoin(&state, &facade, now);
            if let Some(summary) = &summary {
                if let Err(err) = write_summary(&facade, &instance_id, Some(summary)) {
                    warn_summary_once(&state, &instance_id, &err);
                }
            }
        }
        Ok(_) => {}
        Err(err) => tracing::warn!("cluster heartbeat failed: {err}"),
    }
    let dead = window_millis(factory) * DEAD_WINDOWS;
    if let Err(err) = delete_dead_members(&facade, now.saturating_sub(dead), now.saturating_add(dead)) {
        tracing::warn!("cluster member cleanup failed: {err}");
    }
    refresh_peers(&state, factory);
    warn_loopback_peers(&state, factory);
    request_resync(&state);
    // the keyring across members (plans/archive/Sealed-Secrets.md §3.4): this member's loads of pending versions, and those
    // every live member loaded made active
    if let Some(keeper) = factory.seal_keeper() {
        match live_cluster_members(factory, &facade) {
            Ok(members) => {
                let live: Vec<String> = members.into_iter().map(|member| member.instance_id).collect();
                crate::seal::keyring::cluster_beat(&keeper, &facade, &instance_id, &live);
            }
            Err(err) => tracing::warn!("the keyring step of the heartbeat was skipped: {err}"),
        }
    }
}

/// Start a send pass for the peers that may have missed an invalidation, with nothing else queued, so they get their
/// clear without waiting for another write (plans/archive/High-Level-Review.md HL-018).
fn request_resync(state: &Arc<ClusterState>) {
    if lock(&state.peers).dirty.is_empty() {
        return;
    }
    let mut queue = lock(&state.queue);
    queue.resync = true;
    wake_sender(state, &mut queue);
}

/// The heartbeat found no row: peers deleted it after this member's heartbeat stopped for [`DEAD_WINDOWS`] windows.
/// Write it again, so the member is back in their fan-out without a restart.
fn rejoin(state: &ClusterState, facade: &EntityFacade, now: i64) {
    let Some(mut member) = lock(&state.member).clone() else {
        return;
    };
    member.heartbeat = millis_value(now);
    match write_member(facade, &member) {
        Ok(()) => tracing::warn!(
            "cluster member {} had no row (peers took it for dead); registered it again",
            member.instance_id
        ),
        Err(err) => tracing::error!("cluster member {} could not register again: {err}", member.instance_id),
    }
}

/// Run `factory`'s heartbeat every `every` instead of the scheduler interval. Call before [`start`].
#[cfg(all(test, feature = "cluster-tls"))]
pub(crate) fn set_heartbeat_interval(factory: &ExecutionContextFactory, every: Duration) {
    *lock(&ClusterState::of(factory).heartbeat_every) = Some(every);
}

fn fan_out(state: &Arc<ClusterState>, topic: &'static str, message: &TopicMessage) {
    {
        // A single member has no one to tell: with no peers at a recent read, nothing is queued. An older read is not
        // trusted, so a member that joined since is found by the send (and first sent a clear, as a new peer).
        let peers = lock(&state.peers);
        if peers.read_at != 0
            && peers.urls.is_empty()
            && now_millis().saturating_sub(peers.read_at) < EMPTY_PEERS_TRUSTED_MS
        {
            return;
        }
    }
    let mut queue = lock(&state.queue);
    if queue.push(topic, message.clone(), LIMITS) == Queued::Dropped {
        drop(queue);
        count_dropped(state, 1, "the fan-out queue is full");
        // Every peer misses it: each gets the recovery of a gap ahead of its next batch (HL-018).
        let mut peers = lock(&state.peers);
        for base_url in peers.urls.clone() {
            peers.mark_dirty(&base_url);
        }
        return;
    }
    wake_sender(state, &mut queue);
}

/// Count messages that a peer or all of them will not get, and say so now and then.
fn count_dropped(state: &ClusterState, count: u64, why: &str) {
    let before = state.dropped.fetch_add(count, Ordering::Relaxed);
    if before == 0 || (before + count).ilog2() > before.ilog2() {
        tracing::warn!("cluster messages dropped, {} so far: {why}", before + count);
    }
}

/// Wake the sender thread for what `queue` holds, or start it.
fn wake_sender(state: &Arc<ClusterState>, queue: &mut Queue) {
    if queue.sending {
        state.ready.notify_one();
        return;
    }
    let running = Arc::clone(state);
    let spawned = std::thread::Builder::new()
        .name("moqui-cluster-send".to_string())
        .spawn(move || send_loop(&running));
    match spawned {
        Ok(_) => queue.sending = true,
        // The message stays queued for the next try to start the thread.
        Err(err) => tracing::error!("cluster sender thread did not start: {err}"),
    }
}

/// The sender thread: take what is waiting and give it to every live peer's own queue. It ends after [`SENDER_IDLE`] with
/// nothing to send.
fn send_loop(state: &Arc<ClusterState>) {
    loop {
        let batch: Vec<(&'static str, Arc<TopicMessage>)> = {
            let mut queue = lock(&state.queue);
            while queue.messages.is_empty() && !queue.resync {
                let (next, waited) = wait_timeout(&state.ready, queue, SENDER_IDLE);
                queue = next;
                if waited.timed_out() && queue.messages.is_empty() && !queue.resync {
                    queue.sending = false;
                    return;
                }
            }
            state.in_flight.fetch_add(1, Ordering::SeqCst);
            queue.take()
        };
        // A panic in one batch must not end the thread that every later message waits on.
        let sent = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| send_batch(state, &batch)));
        if sent.is_err() {
            tracing::error!("cluster fan-out batch panicked");
        }
        state.in_flight.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Give `batch` to the queue of every live peer, with nothing to those that are to get a clear only.
fn send_batch(state: &Arc<ClusterState>, batch: &[(&'static str, Arc<TopicMessage>)]) {
    let Some(factory) = lock(&state.factory).upgrade() else {
        return;
    };
    let peers = current_peers(state, &factory);
    if peers.is_empty() || sender_or_warn(state).is_none() {
        return;
    }
    let sized: Vec<(&'static str, &Arc<TopicMessage>, usize)> = batch
        .iter()
        .filter_map(|(topic, message)| match payload_bytes(message) {
            Ok(bytes) => Some((*topic, message, bytes.len())),
            Err(err) => {
                tracing::warn!(topic, error = %err, "cluster fan-out message was skipped");
                None
            }
        })
        .collect();
    for base_url in &peers {
        if sized.is_empty() && !lock(&state.peers).dirty.contains_key(base_url) {
            continue;
        }
        let is_private = is_private_way(std::slice::from_ref(base_url));
        OUTBOX.put(state, base_url, |waiting| {
            let (mut kept_back, mut dropped) = (0, 0);
            for (topic, message, size) in &sized {
                // it was made while every peer was reached in private, and this one has come since
                if !is_private && has_sealed_keys(topic, message) {
                    kept_back += 1;
                } else if !waiting.push(topic, message, *size) {
                    dropped += 1;
                }
            }
            if kept_back + dropped > 0 {
                // before its thread can take what waits, so it looks again first
                lock(&state.peers).mark_dirty(base_url);
            }
            if kept_back > 0 {
                count_dropped(
                    state,
                    kept_back,
                    "the keys of rows go over no transport that stores them",
                );
            }
            if dropped > 0 {
                count_dropped(state, dropped, "a member does not take in what it is sent");
            }
        });
    }
}

/// Whether `message` carries sealed keys of rows ([`crate::watch::cluster`]), which may not be stored on their way.
fn has_sealed_keys(topic: &str, message: &TopicMessage) -> bool {
    topic == notify::ENTITY_WATCH && message.body.get("salt").is_some_and(serde_json::Value::is_string)
}

fn sender_or_warn(state: &ClusterState) -> Option<Arc<dyn Sender>> {
    let sender = state.sender();
    if sender.is_none() && !state.no_sender_logged.swap(true, Ordering::Relaxed) {
        tracing::warn!("the cluster has no sender");
    }
    sender
}

/// Post to the peer `base_url` what waited for it, on its own thread.
fn post_to_peer(state: &ClusterState, base_url: &str, mut waiting: Outgoing) {
    let batch = waiting.queue.take();
    let Some(sender) = sender_or_warn(state) else {
        return;
    };
    if peer_down(state, base_url) {
        if !batch.is_empty() {
            // Skipped while down: it misses these messages.
            lock(&state.peers).mark_dirty(base_url);
        }
        return;
    }
    let mut messages: Vec<(&str, Vec<u8>)> = Vec::with_capacity(batch.len());
    for (topic, message) in &batch {
        match payload_bytes(message) {
            Ok(bytes) => messages.push((*topic, bytes)),
            Err(err) => {
                tracing::error!(
                    topic,
                    "a message to the cluster member {base_url} could not be made: {err}"
                );
                lock(&state.peers).mark_dirty(base_url);
            }
        }
    }
    drop(batch);
    // A peer that may have missed an invalidation gets a clear of every entity cache first.
    let mut gap = lock(&state.peers).dirty.get(base_url).copied();
    if gap.is_some() {
        match clear_all_payload() {
            Ok(all) => messages.insert(0, (ENTITY_CACHE_INVALIDATE, all)),
            Err(err) => {
                gap = None;
                tracing::warn!("cluster clear of every entity cache could not be made: {err}");
            }
        }
    }
    if messages.is_empty() {
        return;
    }
    if post_batch_with_retry(&sender, base_url, &messages) {
        let mut peers = lock(&state.peers);
        if gap.is_some() && peers.dirty.get(base_url) == gap.as_ref() {
            peers.dirty.remove(base_url);
        }
    } else {
        // Whatever the batch held, the peer may have missed some of it, and it misses what came meanwhile.
        mark_peer_down(state, base_url);
        lock(&state.peers).mark_dirty(base_url);
        state.outbox.drop_waiting(base_url);
    }
}

/// The payload of a clear of every entity cache, for a peer that may have missed an invalidation.
fn clear_all_payload() -> Result<Vec<u8>, Error> {
    payload_bytes(&TopicMessage {
        origin_id: notify::origin_id().to_string(),
        message_id: crate::entity::uuid_v4().map_err(Error::from)?,
        body: serde_json::json!({ "clearAll": true }),
    })
}

/// The live peers, read again when the heartbeat has not refreshed them within a liveness window, or when the last
/// read found none and is older than [`EMPTY_PEERS_TRUSTED_MS`].
fn current_peers(state: &ClusterState, factory: &ExecutionContextFactory) -> Vec<String> {
    let window = window_millis(factory);
    {
        let peers = lock(&state.peers);
        let age = now_millis().saturating_sub(peers.read_at);
        let trusted = if peers.urls.is_empty() {
            EMPTY_PEERS_TRUSTED_MS
        } else {
            window
        };
        if peers.read_at != 0 && age < trusted {
            return peers.urls.clone();
        }
    }
    refresh_peers(state, factory);
    lock(&state.peers).urls.clone()
}

/// Read the live peers again for the fan-out, and whether this member is in a cluster ([`cluster_detected`]), which
/// tells the membership hook when it changes: the heartbeat, a short check and a send whose list is too old call it. A
/// read that began before the last one applied is dropped; one that fails is logged once until a read succeeds.
fn refresh_peers(state: &ClusterState, factory: &ExecutionContextFactory) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let read = membership::next_read(state);
    match membership::read_peers(state, factory, &facade) {
        Ok(membership::PeerRead { urls, rows_left }) => {
            if state.read_failed_logged.swap(false, Ordering::Relaxed) {
                tracing::info!("cluster fan-out reads the member table again");
            }
            let changed = {
                let mut peers = lock(&state.peers);
                if !membership::newest(&mut peers, read) {
                    return;
                }
                // A peer not in the last list was out of this member's fan-out (its heartbeat fell behind, or its row
                // was deleted and written again) and may have missed invalidations; a new member's clear costs nothing.
                if peers.read_at != 0 {
                    let returned: Vec<String> = urls.iter().filter(|url| !peers.urls.contains(url)).cloned().collect();
                    for url in returned {
                        peers.mark_dirty(&url);
                    }
                }
                // A peer that left is marked again if it returns, so its marker need not be kept meanwhile.
                peers.dirty.retain(|url, _| urls.contains(url));
                let live = !urls.is_empty();
                peers.urls = urls;
                peers.read_at = now_millis();
                membership::set_cluster(&mut peers, live, rows_left)
            };
            if let Some(cluster) = changed {
                membership::tell_membership(state, cluster);
            }
        }
        Err(err) => {
            if !state.read_failed_logged.swap(true, Ordering::Relaxed) {
                tracing::warn!("cluster fan-out could not load members (logged once until a read succeeds): {err}");
            }
        }
    }
}

fn peer_down(state: &ClusterState, base_url: &str) -> bool {
    let mut peers = lock(&state.peers);
    match peers.down_until.get(base_url) {
        Some(until) if Instant::now() < *until => true,
        Some(_) => {
            peers.down_until.remove(base_url);
            false
        }
        None => false,
    }
}

fn mark_peer_down(state: &ClusterState, base_url: &str) {
    let backoff = (*lock(&state.peer_backoff)).unwrap_or(PEER_BACKOFF);
    lock(&state.peers)
        .down_until
        .insert(base_url.to_string(), Instant::now() + backoff);
}

/// Skip a peer of `factory` whose posts failed for `backoff` in place of [`PEER_BACKOFF`]: for a test that waits out
/// the backoff, as the core tests' `set_heartbeat_interval` changes the heartbeat's interval.
#[doc(hidden)]
pub fn set_peer_backoff(factory: &ExecutionContextFactory, backoff: Duration) {
    *lock(&ClusterState::of(factory).peer_backoff) = Some(backoff);
}

/// Whether a member row names this member's session key and cluster certificate, so cluster messages may go to its
/// base URL (SEC-CLU-04): a row a member of another cluster on the same database wrote, or one written by hand with
/// other material, gets none. Before this member has started, every row does.
fn same_material(member: &LoadedMember, own: Option<&Member>) -> bool {
    own.is_none_or(|own| member.session_fp == own.session_fp && member.cert_fp == own.cert_fp)
}

/// Assign a message identity and validate its complete envelope before applying a collaborative edit.
pub fn prepare_message(body: serde_json::Value) -> Result<TopicMessage, Error> {
    let message = TopicMessage {
        origin_id: notify::origin_id().to_string(),
        message_id: crate::entity::uuid_v4().map_err(Error::from)?,
        body,
    };
    payload_bytes(&message)?;
    Ok(message)
}

fn payload_bytes(message: &TopicMessage) -> Result<Vec<u8>, Error> {
    let value = serde_json::json!({
        "origin_id": message.origin_id,
        "message_id": message.message_id,
        "body": message.body,
    });
    let bytes =
        serde_json::to_vec(&value).map_err(|err| Error::new(format!("could not encode cluster message: {err}")))?;
    if bytes.len() > MAX_CLUSTER_BODY {
        return Err(Error::new(format!(
            "cluster message is {} bytes; maximum is {MAX_CLUSTER_BODY}",
            bytes.len()
        )));
    }
    Ok(bytes)
}

/// Post `messages` to one peer in order, sending again, after a short and then a longer wait, the ones a transport
/// failure or a busy peer left unapplied. Each message gets [`RETRIES`] tries: the count starts again when a try gets
/// further. A refused message (4xx) is logged and not sent again. False when the peer took nothing on the last try.
fn post_batch_with_retry(sender: &Arc<dyn Sender>, base_url: &str, messages: &[(&str, Vec<u8>)]) -> bool {
    let mut done = 0;
    let mut tries = 0;
    loop {
        let pending: Vec<(&str, &[u8])> = messages[done..]
            .iter()
            .map(|(topic, payload)| (*topic, payload.as_slice()))
            .collect();
        let BatchOutcome { outcomes, failed } = sender.post_batch(base_url, &pending);
        let taken = outcomes.len().min(pending.len());
        for ((topic, _), outcome) in pending.iter().zip(&outcomes) {
            if let PostOutcome::Rejected(status) = outcome {
                tracing::warn!(
                    base_url,
                    topic,
                    status,
                    "cluster message rejected; peer remains available"
                );
            }
        }
        done += taken;
        if done >= messages.len() {
            return true;
        }
        tries = if taken > 0 { 1 } else { tries + 1 };
        if tries >= RETRIES {
            let err = failed.unwrap_or_else(|| Error::new("the peer answered for fewer messages than it was sent"));
            let topic = messages[done].0;
            let left = messages.len() - done;
            tracing::warn!("cluster post to {base_url} failed for topic {topic} ({left} messages left): {err}");
            return false;
        }
        let wait = usize::try_from(tries - 1).unwrap_or(0).min(RETRY_WAITS.len() - 1);
        std::thread::sleep(RETRY_WAITS[wait]);
    }
}

fn invalidation_body(entity_name: &str, pk_fields: &[String], values: &crate::entity::FieldMap) -> serde_json::Value {
    let mut primary_key = serde_json::Map::new();
    for name in pk_fields {
        if let Some(value) = values.get(name.as_str()).filter(|value| !value.is_null()) {
            primary_key.insert(name.clone(), moqui_lib::json::to_json(value));
        }
    }
    serde_json::json!({
        "entityName": entity_name,
        "primaryKey": primary_key,
    })
}

struct LoadedMember {
    instance_id: String,
    base_url: String,
    heartbeat: Option<i64>,
    session_fp: String,
    cert_fp: String,
    ssh_fp: String,
    version: String,
    edge_link_url: String,
    edge_member_key: String,
    mail_addresses: String,
    lan_pin: String,
}

fn load_members(facade: &EntityFacade) -> Result<Vec<LoadedMember>, Error> {
    let fields: Vec<FieldRef> = MEMBER_COLUMNS.iter().copied().map(FieldRef::new).collect();
    let sql = facade
        .with_entity(MEMBER, |entity, dialect, _| {
            sql_select(entity, dialect, &fields, None, &[], LimitOffset::default()).map(|statement| statement.sql)
        })
        .map_err(Error::from)?;
    let tx = facade.transactions_for(MEMBER).map_err(Error::from)?;
    let rows = with_reserve_tx(&tx, |conn| conn.query(&sql, &[])).map_err(Error::from)?;
    Ok(rows.iter().map(member_from_row).collect())
}

fn member_from_row(row: &DbRow) -> LoadedMember {
    LoadedMember {
        instance_id: row_text(row, "instanceId"),
        base_url: row_text(row, "clusterBaseUrl"),
        heartbeat: row.get("heartbeat").and_then(value_millis),
        session_fp: row_text(row, "sessionKeyHash"),
        cert_fp: row_text(row, "certHash"),
        ssh_fp: row_text(row, "sshHostKeyHash"),
        version: row_text(row, "binaryVersion"),
        edge_link_url: row_text(row, "edgeLinkUrl"),
        edge_member_key: row_text(row, "edgeMemberKey"),
        mail_addresses: row_text(row, "mailAddresses"),
        lan_pin: row_text(row, "lanPin"),
    }
}

/// The SSH host key fingerprint the member at `base_url` registered, for a sender that pins it.
///
/// # Errors
///
/// Returns an error when the member rows cannot be read.
pub fn peer_ssh_fingerprint(facade: &EntityFacade, base_url: &str) -> Result<Option<String>, Error> {
    let base = trim_base(base_url);
    Ok(load_members(facade)?
        .into_iter()
        .find(|member| trim_base(&member.base_url) == base)
        .map(|member| member.ssh_fp)
        .filter(|fingerprint| !fingerprint.is_empty()))
}

fn row_text(row: &DbRow, name: &str) -> String {
    match row.get(name) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => moqui_lib::object::to_plain_string(other),
    }
}

fn write_member(facade: &EntityFacade, member: &Member) -> Result<(), Error> {
    let _authz = entered_authz();
    let fields: Vec<FieldRef> = MEMBER_COLUMNS.iter().copied().map(FieldRef::new).collect();
    let by_id = Condition::equals("instanceId", Value::string(&member.instance_id));
    let mut updated = MEMBER_COLUMNS[1..].to_vec();
    if member.lan_pin.is_none() {
        updated.retain(|column| *column != "lanPin");
    }
    let (select_sql, insert_sql, update_sql) = facade
        .with_entity(MEMBER, |entity, dialect, _| {
            let select_sql = sql_select(entity, dialect, &fields, Some(&by_id), &[], LimitOffset::default())?.sql;
            let insert_sql = sql_insert(entity, dialect, MEMBER_COLUMNS)?;
            let update_sql = sql_update(entity, dialect, &updated, Some(&by_id))?.sql;
            Ok((select_sql, insert_sql, update_sql))
        })
        .map_err(Error::from)?;
    let instance = Value::string(&member.instance_id);
    let insert_params = vec![
        instance.clone(),
        Value::string(&member.base_url),
        member.heartbeat.clone(),
        Value::string(&member.session_fp),
        Value::string(&member.cert_fp),
        Value::string(&member.ssh_fp),
        Value::string(&member.version),
        Value::string(&member.edge_link_url),
        Value::string(&member.edge_member_key),
        Value::string(&member.mail_addresses),
        Value::string(member.lan_pin.as_deref().unwrap_or_default()),
    ];
    // the update's values in the columns' order, then the row's key
    let mut update_params = insert_params[1..=updated.len()].to_vec();
    update_params.push(instance.clone());
    let tx = facade.transactions_for(MEMBER).map_err(Error::from)?;
    with_reserve_tx(&tx, |conn| {
        let rows = conn.query(&select_sql, &[instance])?;
        if rows.is_empty() {
            conn.execute(&insert_sql, &insert_params)?;
        } else {
            conn.execute(&update_sql, &update_params)?;
        }
        Ok(())
    })
    .map_err(Error::from)
}

/// The database server's time in epoch milliseconds, else this host's.
pub fn db_now(facade: &EntityFacade) -> i64 {
    // the statement the database's dialect takes (Oracle FROM DUAL, DB2 and Derby VALUES)
    let read = facade
        .with_group(MEMBER, |_, dialect, _, tx| {
            Ok((dialect.current_timestamp_sql(), tx.clone()))
        })
        .map_err(Error::from)
        .and_then(|(sql, tx)| with_reserve_tx(&tx, |conn| conn.query(sql, &[])).map_err(Error::from));
    read.ok()
        .and_then(|rows| {
            rows.first()
                .and_then(|row| row.columns.first().map(|(_, value)| value.clone()))
        })
        .and_then(|value| value_millis(&value))
        .unwrap_or_else(now_millis)
}

fn millis_value(millis: i64) -> Value {
    jiff::Timestamp::from_millisecond(millis).map_or_else(|_| now_value(), Value::Timestamp)
}

/// Remove the rows of members that stopped long ago, so the table does not keep every instance that ever ran, and of
/// any whose heartbeat is set past `after`, which no member's clock writes (SEC-CLU-89).
fn delete_dead_members(facade: &EntityFacade, before: i64, after: i64) -> Result<(), Error> {
    let _authz = entered_authz();
    let condition = Condition::or(vec![
        Condition::less("heartbeat", millis_value(before)),
        Condition::greater("heartbeat", millis_value(after)),
    ]);
    let statement = facade
        .with_entity(MEMBER, |entity, dialect, _| {
            sql_delete(entity, dialect, Some(&condition))
        })
        .map_err(Error::from)?;
    let tx = facade.transactions_for(MEMBER).map_err(Error::from)?;
    with_reserve_tx(&tx, |conn| {
        conn.execute(&statement.sql, &statement.params)?;
        Ok(())
    })
    .map_err(Error::from)
}

/// A live member whose base URL is a loopback address cannot be reached from another host: say so once, since the
/// fan-out to it fails without a sign otherwise.
fn warn_loopback_peers(state: &ClusterState, factory: &ExecutionContextFactory) {
    let peers = lock(&state.peers).urls.clone();
    if peers.is_empty() || state.loopback_warned.load(Ordering::Relaxed) {
        return;
    }
    let own = cluster_base_url(factory).unwrap_or_default();
    let loopback = |url: &str| url.contains("://127.") || url.contains("://localhost") || url.contains("://[::1]");
    if loopback(&own) || peers.iter().any(|url| loopback(url)) {
        state.loopback_warned.store(true, Ordering::Relaxed);
        tracing::error!(
            "a cluster member has a loopback cluster-member@base-url ({own}, peers {peers:?}); set cluster-member@base-url on each \
             member to an address the others can reach"
        );
    }
}

/// Move this member's heartbeat, and with `summary` write its listener summary in the same update (the row is written
/// anyway, so the summary rides on it). Out: the rows changed, zero when the row is gone.
fn touch_member(facade: &EntityFacade, instance_id: &str, now: i64, summary: Option<&str>) -> Result<u64, Error> {
    let _authz = entered_authz();
    let condition = Condition::equals("instanceId", Value::string(instance_id));
    let columns: &[&str] = if summary.is_some() {
        &["heartbeat", "listenerSummary"]
    } else {
        &["heartbeat"]
    };
    let sql = facade
        .with_entity(MEMBER, |entity, dialect, _| {
            sql_update(entity, dialect, columns, Some(&condition)).map(|statement| statement.sql)
        })
        .map_err(Error::from)?;
    let params: Vec<Value> = std::iter::once(millis_value(now))
        .chain(summary.map(Value::string))
        .chain(std::iter::once(Value::string(instance_id)))
        .collect();
    let tx = facade.transactions_for(MEMBER).map_err(Error::from)?;
    with_reserve_tx(&tx, |conn| conn.execute(&sql, &params)).map_err(Error::from)
}

/// Write this member's listener summary alone (`None` clears it): at a start, and on a row written again by a rejoin.
fn write_summary(facade: &EntityFacade, instance_id: &str, summary: Option<&str>) -> Result<u64, Error> {
    let _authz = entered_authz();
    let condition = Condition::equals("instanceId", Value::string(instance_id));
    let sql = facade
        .with_entity(MEMBER, |entity, dialect, _| {
            sql_update(entity, dialect, &["listenerSummary"], Some(&condition)).map(|statement| statement.sql)
        })
        .map_err(Error::from)?;
    let params = [summary.map_or(Value::Null, Value::string), Value::string(instance_id)];
    let tx = facade.transactions_for(MEMBER).map_err(Error::from)?;
    with_reserve_tx(&tx, |conn| conn.execute(&sql, &params)).map_err(Error::from)
}

/// The listener summary could not be written (the member table has no `listener_summary` column: a datasource with
/// `startup-add-missing` off, or a user without the right to add it): said once, as the member goes on without it.
fn warn_summary_once(state: &ClusterState, instance_id: &str, err: &Error) {
    if !state.summary_warned.swap(true, Ordering::Relaxed) {
        tracing::warn!(
            "cluster member {instance_id}: its listener summary was not written (is ClusterMember.listenerSummary's \
             column, cluster_member.listener_summary, in the database?): {err}; System Home's members table shows none"
        );
    }
}

/// Keep a message too large for a NOTIFY payload, and answer the id the NOTIFY carries instead.
///
/// # Errors
///
/// Returns an error when the row cannot be written.
pub fn store_message(facade: &EntityFacade, topic: &str, payload: &str) -> Result<String, Error> {
    if payload.len() > MAX_CLUSTER_BODY {
        return Err(Error::new("cluster message exceeds the body limit"));
    }
    let _authz = entered_authz();
    let id = crate::entity::uuid_v4().map_err(Error::from)?;
    let sql = facade
        .with_entity(MESSAGE, |entity, dialect, _| {
            sql_insert(
                entity,
                dialect,
                &["clusterMessageId", "topic", "payload", "createdDate"],
            )
        })
        .map_err(Error::from)?;
    let params = [
        Value::string(&id),
        Value::string(topic),
        Value::string(payload),
        millis_value(db_now(facade)),
    ];
    let tx = facade.transactions_for(MESSAGE).map_err(Error::from)?;
    with_reserve_tx(&tx, |conn| {
        conn.execute(&sql, &params)?;
        Ok(())
    })
    .map_err(Error::from)?;
    Ok(id)
}

/// The topic and payload of a message [`store_message`] kept. `None` once it has been pruned.
///
/// # Errors
///
/// Returns an error when the row cannot be read.
pub fn load_message(facade: &EntityFacade, id: &str) -> Result<Option<(String, String)>, Error> {
    let _authz = entered_authz();
    let fields = [FieldRef::new("topic"), FieldRef::new("payload")];
    let by_id = Condition::equals("clusterMessageId", Value::string(id));
    let statement = facade
        .with_entity(MESSAGE, |entity, dialect, _| {
            sql_select(entity, dialect, &fields, Some(&by_id), &[], LimitOffset::default())
        })
        .map_err(Error::from)?;
    let tx = facade.transactions_for(MESSAGE).map_err(Error::from)?;
    let rows = with_reserve_tx(&tx, |conn| conn.query(&statement.sql, &statement.params)).map_err(Error::from)?;
    Ok(rows
        .first()
        .map(|row| (row_text(row, "topic"), row_text(row, "payload"))))
}

/// Delete kept messages older than the cluster's liveness window: every live member has read them by then.
///
/// # Errors
///
/// Returns an error when the rows cannot be deleted.
pub fn prune_messages(factory: &ExecutionContextFactory, facade: &EntityFacade) -> Result<(), Error> {
    let _authz = entered_authz();
    let before = db_now(facade).saturating_sub(window_millis(factory));
    let condition = Condition::less("createdDate", millis_value(before));
    let statement = facade
        .with_entity(MESSAGE, |entity, dialect, _| {
            sql_delete(entity, dialect, Some(&condition))
        })
        .map_err(Error::from)?;
    let tx = facade.transactions_for(MESSAGE).map_err(Error::from)?;
    with_reserve_tx(&tx, |conn| {
        conn.execute(&statement.sql, &statement.params)?;
        Ok(())
    })
    .map_err(Error::from)
}

fn entered_authz() -> Option<crate::context::AuthzGuard> {
    ExecutionContext::with_current(ExecutionContext::disable_authz)
}
