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

//! Where a node's stanzas for other servers go (plans/archive/JMP-Chat.md J4, plans/archive/Edge-Node.md §5.4 "XMPP federation
//! with an edge node"): its own streams ([`Wire::Streams`]), or, on a local node that federates through its edge node
//! (`xmpp-server@s2s-through-edge`), the edge queue ([`Wire::Edge`]): each stanza an item of kind `xmppOut`, keyed by
//! the remote bare JID so each remote's keep their order, which the edge node sends on its own streams
//! ([`send_queued_stanza`]). The edge node's streams bring the other way items of kind `xmppIn`, which
//! [`receive_queued_stanza`] routes here as the node's own router does a stanza from its own streams, and waits for.
//!
//! One s2s identity (the edge node's certificate and dialback secret) for the domain, and an office network that lets
//! out only 443 still federates. An iq's answer does not come back through the queue: [`moqui_core::comms::XmppLink`]'s
//! `request` is refused through the edge node.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, RwLock, Weak};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::edge::queue::{self, NewItem};
use moqui_core::entity::EntityFacade;
use moqui_core::extension::RustServiceFn;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::lock;
use moqui_xmpp::jids;
use moqui_xmpp::minidom::Element;
use moqui_xmpp::s2s::limits::Blocks;
use moqui_xmpp::s2s::S2s;
use moqui_xmpp::session::xml::attr;

use super::s2s::HostRouter;

/// The kind of a stanza from another server, the edge node to the local node.
pub(crate) const KIND_IN: &str = "xmppIn";
/// The kind of a stanza for another server, the local node to the edge node.
pub(crate) const KIND_OUT: &str = "xmppOut";

/// The share of the edge queue's size cap (`edge@queue-max-megabytes`) stanzas may fill it to, in percent, in each
/// direction: mail and the other kinds keep the rest.
pub(crate) const QUEUE_PERCENT: u64 = 50;

/// Where a node's stanzas for other servers go.
#[derive(Clone)]
pub(crate) enum Wire {
    /// Its own streams.
    Streams(Weak<S2s>),
    /// Its edge node's, by the queue.
    Edge(Arc<EdgeOut>),
}

impl Wire {
    /// Send `stanza` (client namespace, from one of the node's JIDs): on the node's streams, or queued for the edge
    /// node.
    pub(crate) fn send(&self, stanza: Element) -> Result<(), String> {
        match self {
            Wire::Streams(s2s) => s2s
                .upgrade()
                .ok_or_else(|| "XMPP federation stopped".to_string())?
                .send(stanza),
            Wire::Edge(out) => out.send(&stanza),
        }
    }

    /// Whether an administrator blocked `domain`, or one it is a subdomain of.
    pub(crate) fn is_blocked(&self, domain: &str) -> bool {
        match self {
            Wire::Streams(s2s) => s2s.upgrade().is_some_and(|s2s| s2s.limits.is_blocked(domain)),
            Wire::Edge(out) => out.blocks.is_blocked(domain),
        }
    }

    /// The wire while it takes stanzas: its streams run, or it is the edge node's queue, which always does.
    pub(crate) fn ready(&self) -> Option<Wire> {
        match self {
            Wire::Streams(s2s) => s2s.upgrade().map(|_| self.clone()),
            Wire::Edge(_) => Some(self.clone()),
        }
    }
}

impl moqui_xmpp::Outbound for Wire {
    fn send(&self, stanza: Element) -> Result<(), String> {
        Wire::send(self, stanza)
    }

    fn reaches(&self, domain: &str) -> bool {
        match self {
            Wire::Streams(s2s) => s2s.upgrade().is_none_or(|s2s| s2s.reaches(domain)),
            // the edge node opens the streams, and holds each pairing's own
            Wire::Edge(_) => true,
        }
    }
}

/// The most stanzas for the edge node may hold while they wait to be queued, in bytes of their text; past it one is
/// refused, as by a stream whose remote takes nothing.
const EDGE_OUT_BYTES: usize = 32 * 1024 * 1024;
/// What a stanza that waits holds besides its text.
const EDGE_OUT_EACH: usize = 128;

/// The local node's stanzas for the edge node: queued as `xmppOut` items, in the order sent, by a thread of its own
/// (the senders run on async tasks, and a queue item is a database row).
pub(crate) struct EdgeOut {
    sender: Mutex<mpsc::Sender<String>>,
    /// The bytes of the stanzas that wait for the thread ([`EDGE_OUT_BYTES`]).
    waiting: Arc<AtomicUsize>,
    /// The domains this node's administrator blocked. The edge node has them too, for this node's domains alone (the
    /// replicated set `xmppBlocks`), so what is checked here is what was on its way.
    pub(super) blocks: Arc<Blocks>,
}

impl EdgeOut {
    /// Start queueing for `factory`'s edge node; the thread ends with the last holder.
    pub(crate) fn start(factory: &Arc<ExecutionContextFactory>) -> Arc<EdgeOut> {
        let (sender, stanzas) = mpsc::channel::<String>();
        let waiting: Arc<AtomicUsize> = Arc::default();
        let taken = Arc::clone(&waiting);
        let factory = Arc::downgrade(factory);
        let spawned = std::thread::Builder::new()
            .name("moqui-xmpp-edge-out".to_string())
            .spawn(move || {
                while let Ok(stanza) = stanzas.recv() {
                    let Some(factory) = factory.upgrade() else {
                        break;
                    };
                    if let Err(err) = enqueue_out(&factory, &stanza) {
                        // the stanza is lost, as one a remote server's stream drops is: the sender's delivery stays
                        // uncertain, and a chat message is tried again by its delivery
                        tracing::error!("XMPP s2s: a stanza for the edge node was not queued: {err}");
                    }
                    taken.fetch_sub(stanza.len() + EDGE_OUT_EACH, Ordering::Relaxed);
                }
            });
        if let Err(err) = spawned {
            tracing::error!("XMPP s2s: the edge queue's thread did not start: {err}");
        }
        Arc::new(EdgeOut {
            sender: Mutex::new(sender),
            waiting,
            blocks: Arc::default(),
        })
    }

    fn send(&self, stanza: &Element) -> Result<(), String> {
        let Some(to) = jids::parse(&attr(stanza, "to")) else {
            return Err("a stanza for another server needs a 'to' JID".to_string());
        };
        if self.blocks.is_blocked(&to.domain) {
            return Err(format!("{} is blocked", to.domain));
        }
        let stanza = String::from(stanza);
        let bytes = stanza.len() + EDGE_OUT_EACH;
        if self.waiting.fetch_add(bytes, Ordering::Relaxed) + bytes > EDGE_OUT_BYTES {
            self.waiting.fetch_sub(bytes, Ordering::Relaxed);
            return Err("too much waits for the edge node's queue".to_string());
        }
        lock(&self.sender)
            .send(stanza)
            .map_err(|_| "the edge queue's thread stopped".to_string())
    }
}

/// The remote bare JID of a stanza's `to`, its conversation key.
fn bare_to(stanza: &Element) -> String {
    jids::parse(&attr(stanza, "to")).map_or_else(String::new, |to| to.bare().to_lowercase())
}

/// Queue `stanza_xml` for the edge node, keyed by its remote bare JID.
fn enqueue_out(factory: &Arc<ExecutionContextFactory>, stanza_xml: &str) -> Result<(), String> {
    let stanza: Element = stanza_xml.parse().map_err(|err| format!("not well formed: {err}"))?;
    let facade = factory.entity().ok_or_else(|| "no entity facade".to_string())?;
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let payload = serde_json::json!({ "stanza": stanza_xml }).to_string();
    // while the edge node is away the stanzas keep to their share of the queue, as those that come in do
    let bytes = u64::try_from(payload.len()).unwrap_or(u64::MAX);
    let (settings, node) = (moqui_core::edge::settings(factory), queue::local_node_id(factory));
    match queue::has_room_within(&facade, &settings, &node, bytes, QUEUE_PERCENT) {
        Ok(true) => {}
        Ok(false) => return Err("the queue is past its share for stanzas".to_string()),
        Err(err) => return Err(err.to_string()),
    }
    let item = NewItem {
        kind: KIND_OUT.to_string(),
        conversation_key: format!("{KIND_OUT}:{}", bare_to(&stanza)),
        idempotency_key: String::new(),
        payload: Some(payload),
        content: None,
        content_location: None,
    };
    queue::enqueue(factory, &facade, None, &item)
        .map(|_| queue::note_queued(&node, bytes))
        .map_err(|err| err.to_string())
}

/// The router a local node federating through its edge node routes `xmppIn` items with.
static LOCAL_ROUTER: RwLock<Option<Weak<HostRouter>>> = RwLock::new(None);

/// The streams an edge node (or an all-in-one node) sends `xmppOut` items on.
static EDGE_STREAMS: RwLock<Option<Weak<S2s>>> = RwLock::new(None);

/// Route `xmppIn` items with `router` from now on.
pub(crate) fn set_local_router(router: &Arc<HostRouter>) {
    *LOCAL_ROUTER.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::downgrade(router));
}

/// Send `xmppOut` items on `s2s` from now on.
pub(crate) fn set_edge_streams(s2s: &Arc<S2s>) {
    *EDGE_STREAMS.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::downgrade(s2s));
}

/// The edge node's streams while they run.
pub(crate) fn edge_streams() -> Option<Arc<S2s>> {
    EDGE_STREAMS
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .and_then(Weak::upgrade)
}

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        features: &["xmpp"],
        register_services,
        ..moqui_core::extension::Extension::EMPTY
    }
}

fn register_services(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, receive_queued_stanza)?;
    moqui_core::rust_service!(map, send_queued_stanza)?;
    super::s2s::register_services(map)?;
    Ok(())
}

fn text(parameters: &BTreeMap<String, Value>, name: &str) -> String {
    parameters.get(name).map(to_plain_string).unwrap_or_default()
}

/// The payload's fields: the stanza and the domain it came from.
fn payload(parameters: &BTreeMap<String, Value>) -> Result<(String, Element), String> {
    let payload: serde_json::Value =
        serde_json::from_str(&text(parameters, "payload")).map_err(|err| format!("the payload is not JSON: {err}"))?;
    let stanza = payload
        .get("stanza")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .parse::<Element>()
        .map_err(|err| format!("the stanza is not well formed: {err}"))?;
    let domain = payload
        .get("domain")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    Ok((domain, stanza))
}

/// Whether the call is the queue's own: by the edge user, for an item whose receipt is here (a service any other
/// caller reached would otherwise inject stanzas).
fn called_by_queue(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Result<bool, LibError> {
    let user = moqui_core::user::current_username().map_err(|err| LibError::new(err.to_string()))?;
    let (item, node) = (text(parameters, "queueItemId"), text(parameters, "pairedNodeId"));
    if item.is_empty() || user.as_deref() != Some(moqui_core::edge::delegate::EDGE_USERNAME) {
        return Ok(false);
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    Ok(facade
        .find(queue::RECEIPT)?
        .eq("pairedNodeId", Value::string(&node))
        .eq("queueItemId", Value::string(&item))
        .select_field("queueItemId")
        .disable_authz()
        .one()?
        .is_some())
}

fn retry_later(reason: impl Into<String>) -> BTreeMap<String, Value> {
    BTreeMap::from([("retryLater".to_string(), Value::string(reason.into()))])
}

/// `XmppServices.receive#QueuedStanza`, the `xmppIn` handler on the local node: a stanza another server sent its edge
/// node, from the domain that stream authenticated, routed as the node's own router does one from its own streams
/// (the user's conversation, a room, a JMP number), waited for. Tried again later while the node does not federate
/// through its edge node yet (its XMPP server starting).
///
/// # Errors
///
/// Returns why the receipt could not be read.
pub fn receive_queued_stanza(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    if !called_by_queue(parameters, facade)? {
        return Err(LibError::new("receive#QueuedStanza is the edge queue's"));
    }
    let (domain, stanza) = payload(parameters).map_err(LibError::new)?;
    if domain.is_empty() {
        return Err(LibError::new("a queued stanza names the domain it came from"));
    }
    let router = LOCAL_ROUTER
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .and_then(Weak::upgrade);
    let Some(router) = router else {
        return Ok(retry_later(
            "this node does not federate through its edge node now (xmpp-server@s2s-through-edge)",
        ));
    };
    if let Err(why) = router.takes_from(&domain, &stanza) {
        tracing::warn!("XMPP s2s: a stanza the edge node queued is not taken: {why}");
        return Ok(BTreeMap::new());
    }
    router.route_now(&domain, stanza);
    Ok(BTreeMap::new())
}

/// `XmppServices.send#QueuedStanza`, the `xmppOut` handler on the edge node: a stanza of its paired node for another
/// server, sent on the edge node's streams when it is from that pairing's XMPP domain (or its rooms' or uploads'). One
/// that cannot go later comes back as an error stanza, to its sender on `xmppIn`. Tried again later while the streams
/// do not run.
///
/// # Errors
///
/// Returns why the stanza is refused: not from the pairing's domain, or one the streams never send.
pub fn send_queued_stanza(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    if !called_by_queue(parameters, facade)? {
        return Err(LibError::new("send#QueuedStanza is the edge queue's"));
    }
    let (_, stanza) = payload(parameters).map_err(LibError::new)?;
    let node = text(parameters, "pairedNodeId");
    let from = jids::parse(&attr(&stanza, "from")).map(|from| from.domain.to_lowercase());
    let Some(from) = from else {
        return Err(LibError::new("a stanza for another server names its sender"));
    };
    let domains = super::edge_domains_of(facade, &node);
    if !domains.contains(&from) {
        return Err(LibError::new(format!(
            "{from} is not the XMPP domain of paired node {node}"
        )));
    }
    let Some(s2s) = edge_streams() else {
        return Ok(retry_later(
            "the edge node's XMPP federation does not run (edge@xmpp-s2s-port)",
        ));
    };
    match s2s.send(stanza) {
        Ok(()) => Ok(BTreeMap::new()),
        // not ours, ours, blocked: never sent
        Err(err) if err.contains("domain of this server") || err.contains("is blocked") || err.contains("needs a") => {
            Err(LibError::new(err))
        }
        Err(err) => Ok(retry_later(err)),
    }
}
