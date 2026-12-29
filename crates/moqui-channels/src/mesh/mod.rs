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

//! The mesh adapters, `meshcore` and `meshtastic` (plans/archive/Chat-Mesh.md §4.2, §4.3, §4.9, CM3, CM11b;
//! docs/interfaces/Chat-Mesh.md): a MeshCore companion radio attached to the server over USB or TCP, as a bridge of type
//! `CbtMeshCore`, or a radio running Meshtastic through its helper process, as a bridge of type `CbtMeshtastic`; one
//! radio a bridge (its `MeshRadio` row). Built on moqui-mesh; not yet checked against a radio (the plan's CM3 and CM11
//! exit checks are open).
//!
//! - **Networks** ([`drivers`], CM13): the adapter works through moqui-mesh's `MeshNetwork` trait and the network's
//!   `NetworkTraits` (text limits, acknowledgements, a channel's sender, what the radio offers); a driver holds what
//!   is its network's own, and gives the adapter its name, bridge type and address network. One adapter instance runs
//!   one driver: MeshCore's is the default ([`MeshAdapter::default`]), another network's adapter
//!   [`MeshAdapter::new`].
//!
//! - **The connection** ([`coordinator`], [`radio`]): one coordinator thread a node claims the leases of the mesh
//!   bridges (`moqui.server.NamedLock (EdgeSender)` rows `mesh:<bridge>`, [`crate::lease`]) and runs a worker for each it holds,
//!   so one node of a cluster holds each radio. A radio that does not connect is logged on its row and tried again; the
//!   others go on. The adapter keeps the bridge's status itself.
//! - **In** ([`inbound`]): a channel message to the room mapped to the channel (`ch:<name>`) as the unverified name
//!   before its colon; a direct message from a registered address (`ChatAddress`) as a line of [`line`] by its user, and
//!   a link code from a radio linked to no one; a stranger gets silence or one line of help.
//! - **Out** ([`ChatBridgeAdapter::deliver`]): to a channel as `Name: text` (the radio puts its own name first; a
//!   person of another network `Ana (XMPP)`, and a relayed message with its origin mark after it, `§q7kab2.m3xdf5`,
//!   never cut by fitting: the adapter declares `relay_marks`, docs/interfaces/Chat-Bridges.md#relays); to a
//!   follower of a room (a `follow:<key>#<room>` mapping, `MeshFollow`) as `tag sender: text`, `0 text` from the
//!   user's room with the node. Fitted by [`fit`]; a direct send waits for the radio's acknowledgement (accepted),
//!   else is tried again ([`RETRY`]: minutes, hours, then daily for a week), first by the known route, then by flood.
//! - **What it says it is** ([`MeshAdapter::capabilities`]): no edits, deletes or reactions; encryption `Transport`;
//!   `text_max` the network's answer limit ([`TEXT_MAX`] on MeshCore); `sender_verified` only where the link to the
//!   radio is trusted ([`radio::link_trusted`]: serial, a TCP radio on a loopback address, or one whose network an
//!   administrator trusts), since the only bridged line posted as a local user is a registered address's direct
//!   message, authenticated by the radios, and whoever holds the link to the radio could post as any registered
//!   address (a channel's sender is an external actor, never a local user).
//! - **A delivery** takes at most [`DELIVER_BUDGET`], well within the bridge layer's lease: no room in the radio's table
//!   of acknowledgements is a [`DeliveryOutcome::Wait`], and a message in parts keeps the split it was first cut into
//!   and the parts acknowledged, so a later attempt sends only the rest.
//! - **Policy and airtime** ([`policy`], [`budget`]; CM4): before its first part goes, a delivery passes its mapping's
//!   filter and its radio's airtime budget by its priority; one the budget cannot take waits (not counted), goes into
//!   its mapping's digest, or, over the radio's queue cap, is dropped. A command's answer over its limit goes as the busy
//!   line, once, then not at all.
//! - **Custody, health and positions** (CM8): a radio's private key kept sealed for a replacement and its advert's
//!   position ([`custody`]); its health on its row and in gauges ([`health`]); a registered address's advertised
//!   position filed for its user's shares that take it, and a person's coordinates sent only when they allow it
//!   ([`positions`]).
//! - **The server's addresses and its clock** (CM15): its local addresses sent unasked to its users' app radios when
//!   they change ([`whereabouts`]); a radio's clock set only from a sure clock ([`clock`]).

pub mod budget;
pub mod clock;
pub mod coordinator;
pub mod custody;
pub mod drivers;
pub mod fit;
pub mod health;
pub mod inbound;
pub mod line;
pub mod policy;
pub mod positions;
pub mod radio;
#[cfg(test)]
mod tests;
pub mod whereabouts;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;
use moqui_core::service::chat_bridge::{
    BridgeInfo, Capabilities, ChatBridgeAdapter, DeliveryOutcome, DeliveryRequest, Encryption, RetrySchedule,
};
use moqui_lib::object::to_plain_string;
use moqui_lib::sync::lock;
use moqui_mesh::{MeshError, NodeKey};

use budget::Hold;
use drivers::Driver;
use fit::{body_of, fit, Fitted};
use radio::Radio;

/// MeshCore's adapter name, a `ChatBridge`'s `adapterName` (and the `CbtMeshCore` enumeration's code); another
/// network's adapter is named by its driver.
pub const ADAPTER: &str = drivers::meshcore::ADAPTER;
/// The lock rows' prefix: `mesh:<bridge>`.
pub const LEASE_PREFIX: &str = "mesh";
/// The characters of a sender's name on the mesh, before its network (`Ana (XMPP)`).
pub const SENDER_MAX: usize = 20;
/// The characters of a chat command's answer in one message on MeshCore (a direct message is 160 bytes; `0 ` goes
/// before it): its traits' [`moqui_mesh::NetworkTraits::answer_text_max`].
pub const TEXT_MAX: u32 = 150;
/// The waits after each failed direct send: a radio out of range comes back in hours or days
/// (plans/archive/Chat-Mesh.md §4.3). The last, a day, repeats, to a week in all.
pub const BACKOFF: [i64; 7] = [
    60_000,
    5 * 60_000,
    15 * 60_000,
    60 * 60_000,
    3 * 60 * 60_000,
    6 * 60 * 60_000,
    24 * 60 * 60_000,
];
/// The mesh's retry schedule: [`BACKOFF`], 14 attempts (about 10 hours of waits, then 7 daily ones).
pub const RETRY: RetrySchedule = RetrySchedule {
    backoff: &BACKOFF,
    max_attempts: 14,
};
/// Wrong link codes a key may send an hour; past them its codes are not read.
const LINK_TRIES: u32 = 5;
/// Wrong link codes one radio hears an hour, from any keys; past them no code it hears is read that hour, and a key
/// that sends one is told once to try later.
const LINK_TRIES_RADIO: u32 = 30;
/// How long the rest of a cut message is kept for `more`.
const MORE_KEEP: Duration = Duration::from_secs(3600);
/// The longest one delivery takes: well within the bridge layer's 60-second lease, past which another node would take
/// the row as lost in flight.
pub const DELIVER_BUDGET: Duration = Duration::from_secs(20);
/// How long a delivery's split and progress are kept for its next attempt: past the schedule's week.
const PROGRESS_KEEP: Duration = Duration::from_secs(8 * 24 * 3600);
const HOUR: Duration = Duration::from_secs(3600);
const DAY: Duration = Duration::from_secs(24 * 3600);

pub(crate) fn now_millis() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// The network an adapter drives: MeshCore unless it was made for another.
#[derive(Clone, Copy)]
struct DriverRef(&'static dyn Driver);

impl Default for DriverRef {
    fn default() -> Self {
        DriverRef(&drivers::meshcore::MESHCORE)
    }
}

/// What the adapter keeps between calls, shared with its node's coordinator and workers.
#[derive(Default)]
pub struct Inner {
    /// Its network's driver.
    driver: DriverRef,
    /// This node's radios, by bridge.
    radios: Mutex<HashMap<String, Arc<Radio>>>,
    coordinator: Mutex<Option<Arc<coordinator::Coordinator>>>,
    timing: Mutex<Option<coordinator::Timing>>,
    /// No coordinator: a test opens its radio's session itself.
    manual: AtomicBool,
    /// When each stranger's key was last answered.
    strangers: Mutex<HashMap<String, Instant>>,
    /// Each radio's stranger answers this hour.
    stranger_hours: Mutex<HashMap<String, (Instant, u32)>>,
    /// Each key's wrong link codes this hour.
    link_tries: Mutex<HashMap<String, (Instant, u32)>>,
    /// The rest of the last message cut for each key, for `more`: when it was cut, and the room it came from (none
    /// for an answer of the node's radio itself).
    more: Mutex<HashMap<(String, String), KeptMore>>,
    /// Each delivery's parts as first cut, and those acknowledged so far, so a retry sends the rest.
    progress: Mutex<HashMap<String, Progress>>,
    /// Each radio's airtime meter, by bridge (CM4): kept across its sessions.
    meters: Mutex<HashMap<String, Arc<budget::Meter>>>,
    /// Held while a channel's message is posted, so two of this node's radios that hear one packet post it once.
    pub(crate) channel_post: Mutex<()>,
}

/// The rest of a cut message, when it was cut, and its room (none for the radio's own answer).
type KeptMore = (String, Instant, Option<String>);

/// A delivery's parts and how far they went.
#[derive(Clone, Debug)]
struct Progress {
    parts: Vec<String>,
    rest: Option<String>,
    done: usize,
    /// The acknowledgement the next part was sent with when the last attempt ran out of time: asked for before the
    /// part is sent again.
    awaiting: Option<u32>,
    /// Its mapping's policy and the radio's budget let it go (CM4): its later attempts are not held again.
    admitted: bool,
    at: Instant,
}

/// Whether a key's link code is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkTry {
    Read,
    /// Too many wrong codes from the key: silence.
    KeyLimited,
    /// Too many wrong codes on the radio: the key is told once to try later.
    RadioLimited {
        tell: bool,
    },
}

impl Inner {
    /// The network's driver.
    pub fn driver(&self) -> &'static dyn Driver {
        self.driver.0
    }

    /// This node's radio of bridge `bridge_id`.
    pub fn radio(&self, bridge_id: &str) -> Option<Arc<Radio>> {
        lock(&self.radios).get(bridge_id).cloned()
    }

    pub(crate) fn add_radio(&self, radio: &Arc<Radio>) {
        lock(&self.radios).insert(radio.bridge_id.clone(), Arc::clone(radio));
    }

    pub(crate) fn remove_radio(&self, radio: &Arc<Radio>) {
        let mut radios = lock(&self.radios);
        if radios
            .get(&radio.bridge_id)
            .is_some_and(|held| Arc::ptr_eq(held, radio))
        {
            radios.remove(&radio.bridge_id);
        }
    }

    /// The rest of a message just cut (of room `room`), for `more`; a message that was not cut leaves the last rest as
    /// it is. Kept an hour, for `key` on `bridge`: a radio that writes through two bridges has a rest of each.
    pub(crate) fn keep_more(&self, bridge: &str, key: &str, rest: Option<String>, room: Option<&str>) {
        if let Some(rest) = rest {
            let mut more = lock(&self.more);
            let now = Instant::now();
            more.retain(|_, (_, at, _)| now.duration_since(*at) < MORE_KEEP);
            more.insert(
                (bridge.to_string(), key.to_string()),
                (rest, now, room.map(str::to_string)),
            );
        }
    }

    /// The rest kept for `key` on `bridge`, unless it is older than an hour or of a room not in `rooms` (those it follows now).
    pub(crate) fn take_more(&self, bridge: &str, key: &str, rooms: &[String]) -> Option<String> {
        let (rest, at, room) = lock(&self.more).remove(&(bridge.to_string(), key.to_string()))?;
        let current = room.as_ref().is_none_or(|room| rooms.contains(room));
        (at.elapsed() < MORE_KEEP && current).then_some(rest)
    }

    /// Forget what was kept for `key` on `bridge` (a follow ended, the key unlinked).
    pub(crate) fn drop_more(&self, bridge: &str, key: &str) {
        lock(&self.more).remove(&(bridge.to_string(), key.to_string()));
    }

    /// A delivery's parts as it was first cut (else `fitted`, kept now), and the parts acknowledged.
    fn progress_of(&self, delivery_id: &str, fitted: impl FnOnce() -> Fitted) -> Progress {
        let mut progress = lock(&self.progress);
        let now = Instant::now();
        progress.retain(|_, kept| now.duration_since(kept.at) < PROGRESS_KEEP);
        progress
            .entry(delivery_id.to_string())
            .or_insert_with(|| {
                let fitted = fitted();
                Progress {
                    parts: fitted.parts,
                    rest: fitted.rest,
                    done: 0,
                    awaiting: None,
                    admitted: false,
                    at: now,
                }
            })
            .clone()
    }

    fn note_awaiting(&self, delivery_id: &str, ack: Option<u32>) {
        if let Some(kept) = lock(&self.progress).get_mut(delivery_id) {
            kept.awaiting = ack;
        }
    }
    fn note_part(&self, delivery_id: &str, done: usize) {
        if let Some(kept) = lock(&self.progress).get_mut(delivery_id) {
            kept.done = done;
            kept.awaiting = None;
        }
    }

    fn end_progress(&self, delivery_id: &str) {
        lock(&self.progress).remove(delivery_id);
    }

    /// Whether a delivery was let go by its policy and budget.
    fn admitted(&self, delivery_id: &str) -> bool {
        lock(&self.progress).get(delivery_id).is_some_and(|kept| kept.admitted)
    }

    fn note_admitted(&self, delivery_id: &str) {
        if let Some(kept) = lock(&self.progress).get_mut(delivery_id) {
            kept.admitted = true;
        }
    }

    /// A delivery's parts replaced by `parts` (the busy line in place of an answer), let go.
    fn replace_parts(&self, delivery_id: &str, parts: Vec<String>) -> Option<Progress> {
        let mut progress = lock(&self.progress);
        let kept = progress.get_mut(delivery_id)?;
        kept.parts = parts;
        kept.rest = None;
        kept.done = 0;
        kept.awaiting = None;
        kept.admitted = true;
        Some(kept.clone())
    }

    /// The airtime meter of bridge `bridge_id`'s radio.
    pub fn meter(&self, bridge_id: &str) -> Arc<budget::Meter> {
        Arc::clone(lock(&self.meters).entry(bridge_id.to_string()).or_default())
    }

    /// Whether a stranger's key may be answered now: once a day a key, [`inbound::STRANGERS_AN_HOUR`] a radio.
    pub(crate) fn stranger_due(&self, key: &str, bridge_id: &str) -> bool {
        let now = Instant::now();
        let mut strangers = lock(&self.strangers);
        strangers.retain(|_, at| now.duration_since(*at) < DAY);
        if strangers.contains_key(key) {
            return false;
        }
        let mut hours = lock(&self.stranger_hours);
        let hour = hours.entry(bridge_id.to_string()).or_insert((now, 0));
        if now.duration_since(hour.0) >= HOUR {
            *hour = (now, 0);
        }
        if hour.1 >= inbound::STRANGERS_AN_HOUR {
            return false;
        }
        hour.1 += 1;
        strangers.insert(key.to_string(), now);
        true
    }

    /// Whether a key's link code is read on radio `bridge_id`: not after [`LINK_TRIES`] wrong ones from the key within
    /// an hour, nor after [`LINK_TRIES_RADIO`] wrong ones the radio heard from any keys.
    pub(crate) fn link_try(&self, key: &str, bridge_id: &str) -> LinkTry {
        let now = Instant::now();
        let mut tries = lock(&self.link_tries);
        tries.retain(|_, (at, _)| now.duration_since(*at) < HOUR);
        if tries.get(key).is_some_and(|(_, count)| *count >= LINK_TRIES) {
            return LinkTry::KeyLimited;
        }
        if tries
            .get(&format!("radio:{bridge_id}"))
            .is_some_and(|(_, count)| *count >= LINK_TRIES_RADIO)
        {
            // told once an hour a key
            let told = format!("told:{key}");
            let tell = !tries.contains_key(&told);
            tries.entry(told).or_insert((now, 1));
            return LinkTry::RadioLimited { tell };
        }
        LinkTry::Read
    }

    pub(crate) fn link_failed(&self, key: &str, bridge_id: &str) {
        let mut tries = lock(&self.link_tries);
        for name in [key.to_string(), format!("radio:{bridge_id}")] {
            tries.entry(name).or_insert((Instant::now(), 0)).1 += 1;
        }
    }

    pub(crate) fn link_done(&self, key: &str) {
        lock(&self.link_tries).remove(key);
    }

    /// The coordinator's timing (a test's own, else the defaults).
    pub fn timing(&self) -> coordinator::Timing {
        lock(&self.timing).clone().unwrap_or_default()
    }
}

/// The mesh adapter. See the module notes.
#[derive(Clone, Default)]
pub struct MeshAdapter {
    inner: Arc<Inner>,
}

impl MeshAdapter {
    /// The adapter of `driver`'s network.
    pub fn new(driver: &'static dyn Driver) -> Self {
        MeshAdapter {
            inner: Arc::new(Inner {
                driver: DriverRef(driver),
                ..Inner::default()
            }),
        }
    }

    pub fn inner(&self) -> &Arc<Inner> {
        &self.inner
    }

    /// An adapter whose bridges start no coordinator: a test opens its radio's session itself ([`radio::Session`]).
    pub fn manual() -> Self {
        let adapter = Self::default();
        adapter.inner.manual.store(true, Ordering::SeqCst);
        adapter
    }

    /// [`MeshAdapter::manual`] of `driver`'s network.
    pub fn manual_of(driver: &'static dyn Driver) -> Self {
        let adapter = Self::new(driver);
        adapter.inner.manual.store(true, Ordering::SeqCst);
        adapter
    }

    /// An adapter whose coordinator runs on `timing`.
    pub fn with_timing(timing: coordinator::Timing) -> Self {
        let adapter = Self::default();
        *lock(&adapter.inner.timing) = Some(timing);
        adapter
    }

    /// This node's coordinator, when one runs.
    pub fn coordinator(&self) -> Option<Arc<coordinator::Coordinator>> {
        lock(&self.inner.coordinator).clone()
    }
}

fn failed(reason: &str, error: impl Into<String>) -> DeliveryOutcome {
    DeliveryOutcome::Failed {
        reason_code: reason.to_string(),
        error: error.into(),
    }
}

fn retry(error: impl Into<String>, not_connected: bool) -> DeliveryOutcome {
    DeliveryOutcome::Retry {
        error: error.into(),
        not_connected,
    }
}

/// What a mapping's external room id names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A channel, `ch:<name>` (`ch:#name` a hashtag channel).
    Channel,
    /// A follower's radio, `follow:<key>#<chatRoomId>`.
    Follow(NodeKey),
}

impl Target {
    pub fn parse(external_room_id: &str) -> Option<Target> {
        if external_room_id.starts_with("ch:") && external_room_id.len() > 3 {
            return Some(Target::Channel);
        }
        let (key, _) = external_room_id.strip_prefix("follow:")?.split_once('#')?;
        (key.len() == 64)
            .then(|| NodeKey::from_hex(key))
            .flatten()
            .map(Target::Follow)
    }
}

fn facade() -> Option<EntityFacade> {
    ExecutionContext::with_current(|ec| ec.factory().entity()).flatten()
}

impl ChatBridgeAdapter for MeshAdapter {
    fn name(&self) -> &str {
        self.inner.driver().adapter()
    }

    fn capabilities(&self, bridge: &BridgeInfo) -> Capabilities {
        let traits = self.inner.driver().traits();
        Capabilities {
            edit: false,
            delete: false,
            reaction: false,
            // nothing on the mesh dedupes a send by our key
            idempotent: false,
            // the radio's airtime budget holds what it cannot take ([`policy`], plans/archive/Chat-Mesh.md §4.4)
            sends_per_minute: 0,
            // the radios encrypt a direct message between them; a channel is shared with everyone who has its secret
            encryption: Encryption::Transport,
            group_max: 0,
            media_max_bytes: 0,
            // only a registered address's direct message, authenticated by the radios, is posted as a local user (a
            // channel's sender is always an external actor, plans/archive/Chat-Mesh.md §4.5); and only a trusted link
            // to the radio keeps another from posting as any registered address
            sender_verified: facade().is_some_and(|facade| radio::link_trusted(&facade, &bridge.chat_bridge_id)),
            text_max: u32::try_from(traits.answer_text_max()).unwrap_or(TEXT_MAX),
            // a channel is a room other servers may map and relay too (plans/archive/Chat-Mesh.md §4.13, §4.14): a
            // relayed message carries its origin mark as text, so it is not relayed back
            relay_marks: true,
        }
    }

    fn keeps_status(&self) -> bool {
        true
    }

    fn start(&self, _bridge: &BridgeInfo) -> Result<(), String> {
        if self.inner.manual.load(Ordering::SeqCst) {
            return Ok(());
        }
        let Some(factory) = ExecutionContext::with_current(|ec| Arc::downgrade(ec.factory())) else {
            return Err("noContext: The mesh bridge started outside a context".to_string());
        };
        coordinator::Coordinator::ensure(&self.inner, &factory)?.wake();
        Ok(())
    }

    fn stop(&self, chat_bridge_id: &str) {
        if let Some(coordinator) = self.coordinator() {
            coordinator.stop_bridge(chat_bridge_id);
        }
    }

    fn retry_schedule(&self) -> RetrySchedule {
        RETRY
    }

    fn deliver(&self, bridge: &BridgeInfo, request: &DeliveryRequest) -> DeliveryOutcome {
        let Some(radio) = self.inner.radio(&bridge.chat_bridge_id) else {
            return self.not_here(bridge);
        };
        if !radio.is_connected() {
            return retry("The radio is not connected", true);
        }
        let deadline = Instant::now() + DELIVER_BUDGET;
        let outcome = match Target::parse(&request.external_room_id) {
            Some(Target::Channel) => self.to_channel(bridge, &radio, request),
            Some(Target::Follow(key)) => self.to_follower(bridge, &radio, &key, request, deadline),
            None => failed("badMapping", "The room's mapping is not a mesh channel or follower"),
        };
        // a delivery that is over keeps no progress
        if matches!(
            outcome,
            DeliveryOutcome::Accepted { .. } | DeliveryOutcome::Failed { .. } | DeliveryOutcome::Uncertain { .. }
        ) {
            self.inner.end_progress(&request.chat_bridge_delivery_id);
        }
        outcome
    }
}

fn millis_of(airtime: Duration) -> i64 {
    i64::try_from(airtime.as_millis()).unwrap_or(i64::MAX)
}

/// A delivery as its policy reads it, before its first part: the request to send, its priority and policy.
type Classified = (DeliveryRequest, budget::Priority, Option<policy::Policy>);

impl MeshAdapter {
    /// A part the radio said was not delivered (a helper's radio, CM11b): failed for a reason sending again will not
    /// change, else tried again.
    fn not_delivered(&self, radio: &Radio, reason: &str) -> DeliveryOutcome {
        if radio.core.not_delivered_final(reason) {
            failed("notDelivered", format!("The radio did not deliver it: {reason}"))
        } else {
            retry(format!("Not delivered: {reason}"), false)
        }
    }

    /// A send for a radio this node does not hold: another node's (it sends it; this one waits), else none's.
    fn not_here(&self, bridge: &BridgeInfo) -> DeliveryOutcome {
        let member = self.coordinator().map(|coordinator| coordinator.member().to_string());
        let held = facade()
            .and_then(|facade| {
                crate::lease::held_by_other(&facade, LEASE_PREFIX, &bridge.chat_bridge_id, member.as_deref()).ok()
            })
            .unwrap_or(false);
        if held {
            DeliveryOutcome::Wait {
                error: "Another node holds the radio".to_string(),
                retry_after_ms: 15_000,
            }
        } else {
            retry("The radio is not connected", true)
        }
    }

    /// A delivery's policy, unless it was let go before: what to send, or what came of it already.
    fn classify(
        &self,
        bridge: &BridgeInfo,
        radio: &Radio,
        request: &DeliveryRequest,
        tag: Option<i64>,
    ) -> Result<Option<Classified>, DeliveryOutcome> {
        if self.inner.admitted(&request.chat_bridge_delivery_id) {
            return Ok(None);
        }
        match policy::classify(bridge, request, tag, radio.meter.now()) {
            policy::Classified::Done(outcome) => Err(outcome),
            policy::Classified::Send {
                request,
                priority,
                policy,
            } => Ok(Some((*request, priority, policy))),
        }
    }

    /// Whether the radio's budget takes a classified delivery's parts (`need` of airtime): `Ok(false)` to send them,
    /// `Ok(true)` to send the busy line in their place (a command's answer over its limit), with the airtime held for
    /// them until they are sent; else what came of it.
    fn admit<'r>(
        &self,
        bridge: &BridgeInfo,
        radio: &'r Radio,
        classified: Option<&Classified>,
        need: impl FnOnce() -> policy::Need,
    ) -> Result<(bool, Option<Hold<'r>>), DeliveryOutcome> {
        let Some((request, priority, policy)) = classified else {
            return Ok((false, None));
        };
        let admitted = match policy::admit(&radio.meter, bridge, request, (*priority, policy.as_ref()), &need()) {
            policy::Admit::Go(hold) => (false, hold),
            policy::Admit::Busy(hold) => (true, hold),
            policy::Admit::Out(outcome) => return Err(outcome),
        };
        self.inner.note_admitted(&request.chat_bridge_delivery_id);
        Ok(admitted)
    }

    /// A channel's message: `Sender: text`, its parts each taken by the radio (no acknowledgement on a channel).
    fn to_channel(&self, bridge: &BridgeInfo, radio: &Radio, request: &DeliveryRequest) -> DeliveryOutcome {
        let not_set = || retry("The channel is not set on the radio yet", false);
        if radio.slot_of(&request.external_room_id).is_none() {
            return not_set();
        }
        let classified = match self.classify(bridge, radio, request, None) {
            Ok(classified) => classified,
            Err(outcome) => return outcome,
        };
        // the text without its mark, when the sender tagged it
        let request = classified.as_ref().map_or(request, |(request, _, _)| request);
        let id = &request.chat_bridge_delivery_id;
        let progress = self.inner.progress_of(id, || {
            // the sender with their network when they are on another (`Ana (XMPP)`), shortened for the mesh
            let sender = request.sender_label(SENDER_MAX).unwrap_or_else(|| "?".to_string());
            // the radio sends `its name: text` within its limit and would cut the rest: it is counted here, and so is
            // the origin mark each part carries, so fitting never cuts it
            let traits = radio.traits();
            let name = if traits.channel_sender_in_text {
                radio.core.identity().map_or(0, |identity| identity.name.len()) + 2
            } else {
                0
            };
            let mark = request.with_relay_mark("").len();
            let coordinates = positions::coordinates_allowed(request, radio.driver.network_enum());
            let max = traits.channel_text_max.saturating_sub(name + mark);
            // a poll's stub fits one part beside its sender (CM16)
            let room = max.saturating_sub(sender.len() + 2);
            let fitted = fit(&format!("{sender}: {}", body_of(request, coordinates, room)), max);
            Fitted {
                parts: fitted.parts.iter().map(|part| request.with_relay_mark(part)).collect(),
                rest: fitted.rest,
            }
        });
        let need = || {
            let parts = progress.parts.iter().skip(progress.done);
            policy::Need {
                ms: parts.map(|part| millis_of(radio.channel_airtime(part))).sum(),
                busy_ms: millis_of(radio.channel_airtime(budget::BUSY_LINE)),
                key: None,
            }
        };
        // the airtime held until the parts went (they count their own as they go)
        let _hold = match self.admit(bridge, radio, classified.as_ref(), need) {
            Ok((false, hold)) => hold,
            // a command's answer on a channel over its limit: nothing goes
            Ok((true, _)) => return failed(policy::BUSY, "Not sent: the node's answers are over their limit"),
            Err(outcome) => return outcome,
        };
        for (at, part) in progress.parts.iter().enumerate().skip(progress.done) {
            let sent_at = u32::try_from(now_millis() / 1000).unwrap_or(u32::MAX);
            // looked up for each part, as the channels may have been set again since the one before
            match radio.send_to_room(&request.external_room_id, part, sent_at) {
                None => return not_set(),
                Some(Ok(())) => self.inner.note_part(id, at + 1),
                Some(Err(MeshError::NotConnected)) => return retry("The radio is not connected", true),
                Some(Err(error)) => return retry(format!("The radio did not take it: {error}"), false),
            }
        }
        DeliveryOutcome::Accepted {
            remote_event_id: format!("out:{id}"),
        }
    }

    /// A room's message to a follower's radio: `tag sender: text`, each part acknowledged by the radio, within
    /// `deadline`.
    fn to_follower(
        &self,
        bridge: &BridgeInfo,
        radio: &Radio,
        key: &NodeKey,
        request: &DeliveryRequest,
        deadline: Instant,
    ) -> DeliveryOutcome {
        let hex = key.to_hex();
        // the follow in force, its address linked to an open account, its follower in the room: else ended, not sent
        let checked = crate::call(
            "org.moqui.chat.MeshServices.check#FollowOut",
            crate::groupme::parameters(&serde_json::json!({"chatBridgeId": bridge.chat_bridge_id,
                "externalKey": hex, "chatRoomId": request.chat_room_id})),
        );
        let checked = match checked {
            Ok(out) => out,
            Err(error) => return retry(format!("The follow was not read: {error}"), false),
        };
        if let Some(reason) = checked
            .get("reasonCode")
            .map(to_plain_string)
            .filter(|reason| !reason.is_empty())
        {
            return failed(&reason, "The room no longer goes to this radio");
        }
        let tag = checked
            .get("tagNum")
            .map(to_plain_string)
            .and_then(|tag| tag.split('.').next().and_then(|whole| whole.parse::<i64>().ok()))
            .unwrap_or(0);
        let quiet = checked
            .get("quietUntil")
            .map(to_plain_string)
            .and_then(|until| until.parse::<i64>().ok())
            .is_some_and(|until| until > now_millis());
        if quiet {
            // a quiet period the follower asked for: this message is not sent to them, now or later
            return DeliveryOutcome::Accepted {
                remote_event_id: format!("quiet:{}", request.chat_bridge_delivery_id),
            };
        }
        let classified = match self.classify(bridge, radio, request, Some(tag)) {
            Ok(classified) => classified,
            Err(outcome) => return outcome,
        };
        // the text without its mark, when the sender tagged it
        let request = classified.as_ref().map_or(request, |(request, _, _)| request);
        let id = &request.chat_bridge_delivery_id;
        // cut once, to the late attempts' limit, so every attempt sends the same parts
        let mut progress = self.inner.progress_of(id, || {
            let coordinates = positions::coordinates_allowed(request, radio.driver.network_enum());
            let max = radio.traits().direct_text_max_late;
            // what goes before the body; a poll's stub fits one part beside it (CM16)
            let before = if tag == 0 {
                "0 ".to_string()
            } else {
                let sender = request.sender_label(SENDER_MAX).unwrap_or_else(|| "?".to_string());
                format!("{tag} {sender}: ")
            };
            let body = body_of(request, coordinates, max.saturating_sub(before.len()));
            fit(&format!("{before}{body}"), max)
        });
        let busy_line = format!("{tag} {}", budget::BUSY_LINE);
        let need = || {
            let parts = progress.parts.iter().skip(progress.done);
            policy::Need {
                ms: parts.map(|part| millis_of(radio.direct_airtime(part))).sum(),
                busy_ms: millis_of(radio.direct_airtime(&busy_line)),
                key: Some(hex.clone()),
            }
        };
        // the airtime held until the parts went (they count their own as they go)
        let _hold = match self.admit(bridge, radio, classified.as_ref(), need) {
            Ok((false, hold)) => hold,
            // over the answers' limit: the busy line goes in the answer's place, once
            Ok((true, hold)) => match self.inner.replace_parts(id, vec![busy_line.clone()]) {
                Some(busy) => {
                    progress = busy;
                    hold
                }
                None => return failed(policy::BUSY, "Not sent: the node's answers are over their limit"),
            },
            Err(outcome) => return outcome,
        };
        // the first attempt by the route the radio knows, the next ones by flood
        if request.attempt >= 2 {
            if let Err(error) = radio.core.reset_route(key) {
                tracing::info!(
                    "Mesh bridge {}: the route was not reset: {error}",
                    bridge.chat_bridge_id
                );
            }
        }
        let attempt = u8::try_from((request.attempt - 1).clamp(0, 3)).unwrap_or(0);
        let mut awaiting = progress.awaiting;
        for (at, part) in progress.parts.iter().enumerate().skip(progress.done) {
            // the part the last attempt ran out of time on: acknowledged since, it is not sent again; still awaited by the
            // radio, it is waited for within this round, else the next round comes when the radio stops waiting
            if let Some(ack) = awaiting.take() {
                match radio.await_pending(ack, deadline) {
                    radio::AckState::Arrived => {
                        self.inner.note_part(id, at + 1);
                        continue;
                    }
                    radio::AckState::Pending(left) => {
                        return DeliveryOutcome::Wait {
                            error: "The radio still waits for the acknowledgement of a part".to_string(),
                            retry_after_ms: i64::try_from(left.as_millis()).unwrap_or(i64::MAX).max(1_000),
                        };
                    }
                    radio::AckState::Gone => {}
                    radio::AckState::Failed(reason) => return self.not_delivered(radio, &reason),
                }
            }
            if deadline.saturating_duration_since(Instant::now()) < radio::ACK_WAIT_MIN {
                // out of time with parts acknowledged: the rest goes next round, not counted as a failed attempt
                return DeliveryOutcome::Wait {
                    error: "The message's parts take longer than one round".to_string(),
                    retry_after_ms: 1_000,
                };
            }
            match radio.send_direct(key, part, attempt, Duration::ZERO) {
                Ok(sent) => match radio.wait_ack(&sent, deadline) {
                    radio::Acked::Yes => self.inner.note_part(id, at + 1),
                    radio::Acked::No => return retry("No acknowledgement from the radio", false),
                    radio::Acked::Failed(reason) => return self.not_delivered(radio, &reason),
                    radio::Acked::OutOfTime => {
                        // this round's time is up, not the radio's: asked for again next round, not counted
                        self.inner.note_awaiting(id, Some(sent.ack));
                        return DeliveryOutcome::Wait {
                            error: "The message's parts take longer than one round".to_string(),
                            retry_after_ms: 1_000,
                        };
                    }
                },
                Err(error @ MeshError::Busy { .. }) => {
                    // the radio's table of expected acknowledgements is full: tried again soon, not counted
                    return DeliveryOutcome::Wait {
                        error: error.to_string(),
                        retry_after_ms: 5_000,
                    };
                }
                Err(MeshError::NotConnected) => return retry("The radio is not connected", true),
                Err(MeshError::AmbiguousNode) => {
                    return failed("ambiguousKey", "Another contact shares this radio's key prefix")
                }
                Err(MeshError::UnknownNode) => {
                    // the radio lost the contact (a full table): it is added again for the next try
                    if let Err(error) = radio.core.keep_contact(key, "") {
                        tracing::warn!(
                            "Mesh bridge {}: a follower was not kept as a contact: {error}",
                            bridge.chat_bridge_id
                        );
                    }
                    return retry("The radio did not have the follower as a contact", false);
                }
                Err(error) => return retry(format!("The radio did not take it: {error}"), false),
            }
        }
        self.inner
            .keep_more(&bridge.chat_bridge_id, &hex, progress.rest, Some(&request.chat_room_id));
        DeliveryOutcome::Accepted {
            remote_event_id: format!("out:{id}"),
        }
    }
}

/// Waits `wait` unless `stop` is set.
pub(crate) fn pause(stop: &AtomicBool, wait: Duration) {
    let until = Instant::now() + wait;
    while Instant::now() < until && !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100).min(until.saturating_duration_since(Instant::now())));
    }
}
