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

//! XMPP federation for the paired nodes' domains (plans/archive/JMP-Chat.md J4, plans/archive/Edge-Node.md §5.4): what other
//! servers send to a paired node's domain (its own, `rooms.` and `upload.`, by each pairing's last Configure) is taken
//! here, whether the node is up or away, and queued to it.
//!
//! - **The domains** are the pairings' ([`EdgeRoutes::domains`], the host table's copy), which the streams serve from
//!   ([`EdgeRoutes::refresh`] keeps [`S2s::set_domains`] current). The edge node's certificates (`runtime/cert`) and
//!   dialback secret are the domains' s2s identity.
//! - **Known JIDs.** Each paired node replicates its users, its rooms open to other servers and its JMP numbers (set
//!   [`JID_SET`]); a stanza to any other JID of its domains goes no further, the node up or away: to a room or number it
//!   is answered not found, and to a username it is dropped with no answer, as the node drops what a user does not take,
//!   so a stranger is not told who has an account. Until a node's set has been sent whole, a stanza is queued and the
//!   node decides.
//! - **Blocked servers.** Each paired node replicates the servers its administrator blocks (set [`BLOCK_SET`]), and the
//!   streams refuse them for that node's domains alone ([`Blocks::set_each`]); the edge node's own list
//!   (`super::blocks`) holds for every domain.
//! - **In, queued** (`xmppIn`, keyed by the local bare JID, so each user's, room's and number's keep their order): a
//!   message, and presence while the node is up (subscriptions while it is away too). The node's
//!   `XmppServices.receive#QueuedStanza` routes it as from its own streams. A stanza queued twice (the same id from
//!   the same sender) is one item.
//! - **Refused here:** an iq to a JID (`recipient-unavailable` while the node is away, else `service-unavailable` as the
//!   node answers today), a room join while it is away (`recipient-unavailable`); available and unavailable presence
//!   while it is away is dropped. An iq to the domain itself (ping, disco) is answered here.
//! - **Out:** the node's stanzas come up as `xmppOut` items (`wire::send_queued_stanza`) and leave on these streams.
//!
//! The work that reads the copies and writes the queue runs on a thread of its own, in the order stanzas came, so a
//! stream's task never waits on the database. At most [`WAITING`] stanzas wait for it; past that a stream hands on
//! nothing more, and what its server sends waits there. While a node's queue is past [`QUEUE_PERCENT`] of its size cap a
//! message for it is returned to its sender (`resource-constraint`, to try again) and presence is dropped.

use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc, Mutex, OnceLock, Weak};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::edge::queue::{self, NewItem};
use moqui_core::edge::replica;
use moqui_core::entity::EntityFacade;
use moqui_lib::sync::lock;
use moqui_xmpp::minidom::Element;
use moqui_xmpp::s2s::limits::Blocks;
use moqui_xmpp::s2s::S2s;
use moqui_xmpp::session::xml::{attr, stanza_error};
use moqui_xmpp::{jids, Place, Router};
use tokio::sync::Semaphore;

use super::wire::{KIND_IN, QUEUE_PERCENT};

/// The replicated set of each paired node's JIDs: its users, its rooms open to other servers and its JMP numbers.
pub(crate) const JID_SET: &str = "xmppJids";
/// The replicated set of the servers each paired node's administrator blocks.
const BLOCK_SET: &str = "xmppBlocks";
/// The most blocked servers taken from one paired node.
const MAX_BLOCKS: usize = 10_000;
const USER: &str = "moqui.security.UserAccount";
const ROOM: &str = "moqui.chat.ChatRoom";
const NUMBER: &str = "moqui.call.PhoneNumber";
/// The most copies the known JIDs are built from.
const MAX_COPIES: usize = 1_000_000;
/// How often the domains served, and the servers each blocks, are read again from the pairings.
const REFRESH: std::time::Duration = std::time::Duration::from_secs(1);
/// The most stanzas that wait for the queueing thread.
const WAITING: usize = 64;
/// The domain the streams name while no pairing has one: reserved, so nothing reaches it.
pub(crate) const NO_DOMAIN: &str = "edge.invalid";

/// The JIDs one paired node has, from its copies.
#[derive(Default)]
struct NodeJids {
    /// User localparts (the escaped username), of users not disabled.
    users: HashSet<String>,
    /// Room localparts of rooms open to other servers.
    rooms: HashSet<String>,
    /// Numbers with messaging.
    numbers: HashSet<String>,
}

/// The paired nodes' JIDs, built again when a batch of the set was applied.
#[derive(Default)]
struct KnownJids {
    built_at: Option<u64>,
    /// The nodes whose set has been sent whole.
    loaded: HashSet<String>,
    nodes: HashMap<String, NodeJids>,
}

/// Whether a JID exists on its node, as the copies say.
#[derive(Debug, PartialEq, Eq)]
enum Known {
    Yes,
    No,
    /// The node's set has not been sent whole yet: the node decides.
    NotLoaded,
}

fn field(fields: &serde_json::Value, name: &str) -> String {
    fields
        .get(name)
        .map(|value| match value {
            serde_json::Value::String(text) => text.clone(),
            serde_json::Value::Null => String::new(),
            other => other.to_string(),
        })
        .unwrap_or_default()
}

impl KnownJids {
    fn rebuild(&mut self, facade: &EntityFacade) {
        let count = replica::applied_count(facade, JID_SET);
        if self.built_at == Some(count) {
            return;
        }
        let values = match replica::list_values(facade, None, JID_SET, None, MAX_COPIES) {
            Ok(values) => values,
            Err(err) => {
                tracing::error!("XMPP s2s (edge): the paired nodes' JIDs were not read: {err}");
                return;
            }
        };
        let mut nodes: HashMap<String, NodeJids> = HashMap::new();
        for value in values {
            let jids = nodes.entry(value.paired_node_id.clone()).or_default();
            match value.entity_name.as_str() {
                USER => {
                    let username = field(&value.fields, "username");
                    if !username.is_empty() && field(&value.fields, "disabled") != "Y" {
                        jids.users.insert(jids::escape_node(&username));
                    }
                }
                ROOM if field(&value.fields, "federationEnabled") == "Y" => {
                    jids.rooms.insert(jids::room_node(&field(&value.pk, "chatRoomId")));
                }
                NUMBER if !field(&value.fields, "messagingBridgeId").is_empty() => {
                    jids.numbers.insert(field(&value.pk, "phoneNumber"));
                }
                _ => {}
            }
        }
        self.loaded = replica::cursors(facade, None)
            .unwrap_or_default()
            .into_iter()
            .filter(|cursor| cursor.set_name == JID_SET && cursor.snapshot_date.is_some())
            .map(|cursor| cursor.paired_node_id)
            .collect();
        self.nodes = nodes;
        self.built_at = Some(count);
    }

    /// Whether `node` has the JID of `localpart` on its users' domain (`room` false) or its rooms' domain.
    fn find(&self, node: &str, localpart: &str, room: bool) -> Known {
        let found = self.nodes.get(node).is_some_and(|jids| {
            if room {
                jids.rooms.contains(localpart)
            } else if localpart.starts_with('+') {
                jids.numbers.contains(localpart)
            } else {
                jids.users.contains(localpart)
            }
        });
        if found {
            Known::Yes
        } else if self.loaded.contains(node) {
            Known::No
        } else {
            Known::NotLoaded
        }
    }
}

/// Whether `localpart` of a users' domain (`room` false) is a username's, not a number's: another server is not told
/// whether there is such a user, while a room or number that is not here is answered not found.
fn is_username(localpart: &str, room: bool) -> bool {
    !room && !localpart.starts_with('+')
}

/// What the paired nodes' block lists were read for: the count of the batches applied, and the domains served.
type BlocksRead = (u64, Vec<(String, String)>);

/// The servers of `copies` ([`BLOCK_SET`]) with a `blockedDate`: one without is listed, not blocked.
fn blocked_servers(copies: &[replica::ReplicaValue]) -> Vec<String> {
    copies
        .iter()
        .filter(|copy| !field(&copy.fields, "blockedDate").is_empty())
        .map(|copy| field(&copy.pk, "remoteDomain"))
        .filter(|domain| !domain.is_empty())
        .collect()
}

/// A stanza for a paired node, to check against the copies and queue.
struct Work {
    node: String,
    domain: String,
    stanza: Element,
    room: bool,
    /// Kept until it is queued.
    _place: Place,
}

/// What other servers send the paired nodes' domains, and where it goes.
pub(crate) struct EdgeRoutes {
    factory: Weak<ExecutionContextFactory>,
    s2s: OnceLock<Weak<S2s>>,
    work: Mutex<mpsc::Sender<Work>>,
    /// The places of the stanzas `work` holds.
    places: Arc<Semaphore>,
    /// The node's own domains on an all-in-one node, never a pairing's.
    own: Vec<String>,
}

impl EdgeRoutes {
    /// Routes for `factory`'s pairings, its own `own` domains left to the server's router.
    pub(crate) fn start(factory: &Arc<ExecutionContextFactory>, own: Vec<String>) -> Arc<EdgeRoutes> {
        let (sender, works) = mpsc::channel::<Work>();
        let routes = Arc::new(EdgeRoutes {
            factory: Arc::downgrade(factory),
            s2s: OnceLock::new(),
            work: Mutex::new(sender),
            places: Arc::new(Semaphore::new(WAITING)),
            own,
        });
        let weak = Arc::downgrade(&routes);
        let spawned = std::thread::Builder::new()
            .name("moqui-xmpp-edge-in".to_string())
            .spawn(move || {
                let mut known = KnownJids::default();
                while let Ok(work) = works.recv() {
                    let Some(routes) = weak.upgrade() else {
                        break;
                    };
                    routes.queue(&mut known, work);
                }
            });
        if let Err(err) = spawned {
            tracing::error!("XMPP s2s (edge): the queueing thread did not start: {err}");
        }
        routes
    }

    /// Send replies, and `xmppOut` items, on `s2s`.
    pub(crate) fn attach(&self, s2s: &Arc<S2s>) {
        let _ = self.s2s.set(Arc::downgrade(s2s));
        super::wire::set_edge_streams(s2s);
    }

    /// Each pairing's domains: (node, domain) for its own, `rooms.` and `upload.`, lower case.
    pub(crate) fn domains(&self) -> Vec<(String, String)> {
        let Some(server) = crate::edge_link::hook::edge_server() else {
            return Vec::new();
        };
        server
            .hosts
            .xmpp_domains()
            .into_iter()
            .filter(|(_, domain)| !domain.is_empty() && !self.own.contains(domain))
            .flat_map(|(node, domain)| {
                [
                    (node.clone(), domain.clone()),
                    (node.clone(), format!("rooms.{domain}")),
                    (node, format!("upload.{domain}")),
                ]
            })
            .collect()
    }

    /// Serve the pairings' domains now (after `own`, an all-in-one node's own), or [`NO_DOMAIN`] while there are none.
    pub(crate) fn refresh(&self, s2s: &S2s) {
        let mut domains = self.own.clone();
        domains.extend(self.domains().into_iter().map(|(_, domain)| domain));
        if domains.is_empty() {
            domains.push(NO_DOMAIN.to_string());
        }
        if s2s.domains() != domains {
            tracing::info!("XMPP s2s (edge): serving {}", domains.join(", "));
            s2s.set_domains(domains);
        }
    }

    /// The servers each paired node blocks, by each of its `domains` (node, domain), from its copies.
    fn read_blocks(&self, domains: &[(String, String)]) -> Result<Vec<(String, Vec<String>)>, String> {
        let factory = self.factory.upgrade().ok_or("the server is stopping")?;
        let facade = factory.entity().ok_or("no entity facade")?;
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let mut nodes: HashMap<&str, Vec<String>> = HashMap::new();
        for (node, _) in domains {
            if nodes.contains_key(node.as_str()) {
                continue;
            }
            let copies = replica::list_values(&facade, Some(node), BLOCK_SET, None, MAX_BLOCKS)
                .map_err(|err| format!("paired node {node}: {err}"))?;
            if copies.len() == MAX_BLOCKS {
                tracing::warn!(
                    "XMPP s2s (edge): paired node {node} lists {MAX_BLOCKS} servers or more; the rest are not read"
                );
            }
            nodes.insert(node, blocked_servers(&copies));
        }
        Ok(domains
            .iter()
            .filter_map(|(node, domain)| Some((domain.clone(), nodes.get(node.as_str())?.clone())))
            .collect())
    }

    /// Set in `blocks` what the paired nodes block, when their copies or their domains changed since `read`.
    async fn refresh_blocks(self: Arc<Self>, blocks: Arc<Blocks>, read: &mut Option<BlocksRead>) {
        let Some(count) = self
            .factory
            .upgrade()
            .and_then(|factory| factory.entity())
            .map(|facade| replica::applied_count(&facade, BLOCK_SET))
        else {
            return;
        };
        let now = (count, self.domains());
        if read.as_ref() == Some(&now) {
            return;
        }
        let domains = now.1.clone();
        match tokio::task::spawn_blocking(move || self.read_blocks(&domains)).await {
            Ok(Ok(lists)) => {
                if blocks.set_each(lists) {
                    tracing::info!("XMPP s2s (edge): the servers the paired nodes block changed");
                }
                *read = Some(now);
            }
            // what was blocked stays blocked
            Ok(Err(err)) => tracing::error!("XMPP s2s (edge): the servers the paired nodes block were not read: {err}"),
            Err(err) => tracing::error!("XMPP s2s (edge): reading the servers the paired nodes block failed: {err}"),
        }
    }

    /// Keep `s2s` serving the pairings' domains as they come and go, and refusing the servers each blocks, while it
    /// runs.
    pub(crate) fn keep_fresh(self: &Arc<Self>, s2s: &Arc<S2s>, runtime: &tokio::runtime::Handle) {
        self.refresh(s2s);
        let (routes, s2s) = (Arc::downgrade(self), Arc::downgrade(s2s));
        runtime.spawn(async move {
            let mut tick = tokio::time::interval(REFRESH);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut read = None;
            loop {
                tick.tick().await;
                let (Some(routes), Some(s2s)) = (routes.upgrade(), s2s.upgrade()) else {
                    break;
                };
                routes.refresh(&s2s);
                let blocks = Arc::clone(&s2s.limits.blocks);
                drop(s2s);
                routes.refresh_blocks(blocks, &mut read).await;
            }
        });
    }

    /// The paired node of `domain`, and whether it is its rooms' domain.
    pub(crate) fn node_of(&self, domain: &str) -> Option<(String, bool)> {
        self.domains()
            .into_iter()
            .find(|(_, of)| of == domain)
            .map(|(node, of)| (node, of.starts_with("rooms.")))
    }

    fn reply(&self, stanza: Element) {
        let Some(s2s) = self.s2s.get().and_then(Weak::upgrade) else {
            return;
        };
        if let Err(err) = s2s.send(stanza) {
            tracing::debug!("XMPP s2s (edge): a reply did not go: {err}");
        }
    }

    /// Check `work` against the copies and queue it for its node, or answer it not found, or drop it ([`is_username`]).
    fn queue(&self, known: &mut KnownJids, work: Work) {
        let Some(factory) = self.factory.upgrade() else {
            return;
        };
        let Some(facade) = factory.entity() else {
            return;
        };
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        known.rebuild(&facade);
        let to = jids::parse(&attr(&work.stanza, "to"));
        let localpart = to.as_ref().and_then(|to| to.node.clone()).unwrap_or_default();
        let unknown = known.find(&work.node, &localpart, work.room) == Known::No;
        if unknown && !is_username(&localpart, work.room) {
            if work.stanza.name() == "message" && attr(&work.stanza, "type") != "error" {
                self.reply(stanza_error(&work.stanza, "cancel", "item-not-found", None));
            }
            return;
        }
        let stanza_xml = String::from(&work.stanza);
        let id = attr(&work.stanza, "id");
        let bare_to = to.map(|to| to.bare().to_lowercase()).unwrap_or_default();
        let item = NewItem {
            kind: KIND_IN.to_string(),
            conversation_key: format!("{KIND_IN}:{bare_to}"),
            // the same stanza again (a stream resent it) is one item
            idempotency_key: if id.is_empty() {
                String::new()
            } else {
                format!("{}:{}:{id}", work.domain, attr(&work.stanza, "from").to_lowercase())
            },
            payload: Some(serde_json::json!({ "domain": work.domain, "stanza": stanza_xml }).to_string()),
            content: None,
            content_location: None,
        };
        let bytes = item
            .payload
            .as_ref()
            .map_or(0, |payload| u64::try_from(payload.len()).unwrap_or(u64::MAX));
        let settings = moqui_core::edge::settings(&factory);
        let queued = match queue::has_room_within(&facade, &settings, &work.node, bytes, QUEUE_PERCENT) {
            // no such user: gone with no word, as the node does with a message its user does not take
            Ok(true) if unknown => return,
            Ok(true) => queue::enqueue(&factory, &facade, Some(&work.node), &item).map_err(|err| err.to_string()),
            Ok(false) => Err("its queue is past its share for stanzas".to_string()),
            Err(err) => Err(err.to_string()),
        };
        match queued {
            Ok(queued) if queued.created => queue::note_queued(&work.node, bytes),
            Ok(_) => {}
            Err(err) => self.not_queued(&work, &err),
        }
    }

    /// Say that `work` was not queued, and return a message to its sender to try again.
    fn not_queued(&self, work: &Work, err: &str) {
        tracing::error!(
            "XMPP s2s (edge): a {} from {} for paired node {} was not queued: {err}",
            work.stanza.name(),
            work.domain,
            work.node
        );
        if work.stanza.name() == "message" && attr(&work.stanza, "type") != "error" {
            self.reply(stanza_error(&work.stanza, "wait", "resource-constraint", None));
        }
    }

    /// Route `stanza` from `domain` to the paired node of its `to`, which [`EdgeRoutes::node_of`] named.
    pub(crate) fn route_to(&self, domain: &str, stanza: Element, node: String, room: bool, place: Place) {
        let kind = attr(&stanza, "type");
        if stanza.name() == "iq" && matches!(kind.as_str(), "result" | "error") {
            return;
        }
        let to = jids::parse(&attr(&stanza, "to"));
        let to_server = to.as_ref().is_some_and(|to| to.node.is_none() && to.resource.is_none());
        if stanza.name() == "iq" {
            if !matches!(kind.as_str(), "get" | "set") {
                return;
            }
            if to_server {
                return self.reply(super::s2s::server_answer(&stanza));
            }
            return self.reply(if self.up(&node) {
                stanza_error(&stanza, "cancel", "service-unavailable", None)
            } else {
                stanza_error(&stanza, "wait", "recipient-unavailable", None)
            });
        }
        if !matches!(stanza.name(), "message" | "presence") || to_server {
            return;
        }
        // one returned to a user or a room, which neither takes; one to a number fails its text's delivery
        let to_number = !room
            && to
                .as_ref()
                .is_some_and(|to| to.node.as_deref().is_some_and(|node| node.starts_with('+')));
        if kind == "error" && !to_number {
            return;
        }
        if stanza.name() == "presence" && !self.up(&node) {
            let subscription = matches!(
                kind.as_str(),
                "subscribe" | "subscribed" | "unsubscribe" | "unsubscribed"
            );
            if !subscription {
                // a room join while the node is away is refused; other presence is not kept
                if room && kind.is_empty() {
                    self.reply(stanza_error(&stanza, "wait", "recipient-unavailable", None));
                }
                return;
            }
        }
        let work = Work {
            node,
            domain: domain.to_string(),
            stanza,
            room,
            _place: place,
        };
        if lock(&self.work).send(work).is_err() {
            tracing::error!("XMPP s2s (edge): the queueing thread stopped");
        }
    }

    /// Whether `node` is linked and takes work now.
    fn up(&self, node: &str) -> bool {
        crate::edge_link::hook::edge_server().is_some_and(|server| server.takes_work(node))
    }
}

impl Router for EdgeRoutes {
    fn place(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = Place> + Send + '_>> {
        Box::pin(Place::of(&self.places))
    }

    fn route(&self, domain: &str, stanza: Element, place: Place) {
        let to = jids::parse(&attr(&stanza, "to"));
        let Some((node, room)) = to.as_ref().and_then(|to| self.node_of(&to.domain.to_lowercase())) else {
            tracing::debug!(
                "XMPP s2s (edge): a {} from {domain} to {} names no paired node's domain",
                stanza.name(),
                attr(&stanza, "to")
            );
            return;
        };
        self.route_to(domain, stanza, node, room, place);
    }
}

#[cfg(test)]
#[path = "edge_s2s_tests.rs"]
mod tests;
