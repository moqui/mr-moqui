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

//! Chat actors and the bridge layer's Rust half (plans/archive/Comms-Framework.md §4.1, §4.3, §4.4; C1). The entities are
//! `framework/entity/ChatEntities.xml`; the inbound side (`ingest#Event`) and the screens' reads are
//! `org.moqui.chat.ChatBridgeServices`.
//!
//! - `get#LocalActors`: the `ChatActor` of each local user, made on first use. A local actor's id is its userId (an
//!   external actor's id is sequenced with the prefix `XA`), so two callers that make one user's actor at once both
//!   write the same row, and a reader by user needs no lookup.
//! - The adapter contract: a [`ChatBridgeAdapter`] serves a `ChatBridge` row whose `adapterName` (or its network's code)
//!   is the adapter's [`name`](ChatBridgeAdapter::name). A framework crate lists its adapters in
//!   [`crate::extension::Extension::chat_bridge_adapters`]; [`register_adapter`] adds one to a factory at run time (the
//!   tests' in-memory adapter). It answers its [`Capabilities`], starts and stops with its bridge, and delivers one event
//!   at a time. Protocol I/O is the adapter's, above this crate; `deliver` is called on a worker thread and may block.
//!   Behind an edge node a webhook's signature is checked where its key is ([`WebhookVerification`]): on the edge node
//!   for a public key it replicates, else on this node before the queued request is applied.
//! - Outbound delivery. `append#Event` writes a `ChatBridgeDelivery` row for each mapping the event goes to, in the
//!   event's transaction, and `wake#BridgeDelivery` wakes this node's worker once that transaction commits. The worker
//!   ([`start`]: a thread per node, woken, and once a minute while any bridge exists, and once at start, so rows a
//!   crash left are picked up) sees which bridges have work and gives each to one of a few threads (`jobs`), so a
//!   network that is slow, or a person's own server, holds up nobody else's sends. A bridge's work is its adapter's
//!   start, then each mapping's oldest pending row, claimed with a conditional update that takes a lease
//!   ([`LEASE_MILLIS`], renewed on a thread of its own while the send runs), so one node sends it; rows of other mappings
//!   go on when one fails.
//!   After [`JOB_TIME`] the rest waits behind the other bridges. Every
//!   attempt carries the row's stable idempotency key. A row whose last attempt was lost (its lease ran out with no
//!   outcome: a crash) is sent again to an adapter that dedupes by that key, and ends `CdsUncertain` for one that
//!   cannot. A failure waits [`BACKOFF`], up to [`MAX_ATTEMPTS`] (an adapter's own [`RetrySchedule`] where it has one:
//!   a mesh radio's is longer); a permanent one fails at once. A failed or uncertain
//!   row stays visible with an authorized retry (`ChatBridgeServices.retry#Delivery`). Sends to a bridge are capped
//!   per minute on each node (the bridge's `sendsPerMinute`, else the adapter's). An adapter that panics is taken as a
//!   crash: the row keeps its lease and is tried again when it runs out. A node that stops begins no send, and waits
//!   [`STOP_WAIT`] for those that run; one cut off then is logged and is as a lost one at the next start.
//! - `get#BridgeCapabilities` (what each bridge's adapter supports, so an edit, delete or reaction it cannot carry is
//!   refused before the change, and its network's [`Encryption`] for the room's label), `check#BridgeToken` (an
//!   adapter's inbound token against the bridge's hash) and
//!   `run#BridgeDeliveries` (one round now, at a given time: the tests' simulated clock).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use moqui_db::sql::Condition;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use moqui_lib::sync::{lock, read, write};
use sha2::Digest;

use crate::context::framework_thread;
use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::{EntityFacade, EntityValue};
use crate::transaction::TransactionAttribute;

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, get_local_actors)?;
    rust_service!(map, wake_bridge_delivery)?;
    rust_service!(map, run_bridge_deliveries)?;
    rust_service!(map, get_bridge_capabilities)?;
    rust_service!(map, lookup_bridge_number)?;
    rust_service!(map, check_bridge_token)?;
    web::register(map)?;
    edge::register(map)?;
    provider::register(map)?;
    relay::register(map)?;
    files::register(map)?;
    Ok(())
}

const ACTOR: &str = "moqui.chat.ChatActor";
const BRIDGE: &str = "moqui.chat.ChatBridge";
const MAPPING: &str = "moqui.chat.ChatRoomBridge";
const DELIVERY: &str = "moqui.chat.ChatBridgeDelivery";
const EVENT: &str = "moqui.chat.ChatEvent";
const EXTERNAL_EVENT: &str = "moqui.chat.ChatEventExternal";

const PENDING: &str = "CdsPending";
const ACCEPTED: &str = "CdsAccepted";
const FAILED: &str = "CdsFailed";
const UNCERTAIN: &str = "CdsUncertain";

/// How long a node holds a row it is sending; it renews it every [`RENEW`] while the send runs ([`renew_while_running`]).
pub const LEASE_MILLIS: i64 = 60_000;
/// How often the leases of the sends that run are renewed.
const RENEW: Duration = Duration::from_secs(20);
/// How long a bridge's deliveries go on before the rest waits behind the other bridges' work.
const JOB_TIME: Duration = Duration::from_secs(60);
/// How long a node that stops waits for the sends that run before it stops their adapters.
const STOP_WAIT: Duration = Duration::from_secs(5);
/// The waits after each start an adapter refused, the last repeated; a changed bridge is tried at once.
const START_WAITS: [i64; 3] = [5_000, 30_000, 120_000];
/// The waits after each failed attempt; the last repeats. The default [`RetrySchedule`].
pub const BACKOFF: [i64; 6] = [5_000, 30_000, 120_000, 600_000, 1_800_000, 3_600_000];
/// Attempts of a row in all, before it fails. The default [`RetrySchedule`].
pub const MAX_ATTEMPTS: i64 = 8;
/// The rows of one mapping a round sends at most, so one busy mapping does not hold the others up.
const PER_MAPPING: usize = 20;
/// The last error of a bridge that is held while the account of the person whose bridge it is is closed ([`note_held`]).
const HELD: &str = "held: the account of the person whose bridge this is is closed";
/// How often the worker looks without being woken, while bridges exist.
const SWEEP: Duration = Duration::from_secs(60);

// ---- the adapter contract ----

/// A bridge as its adapter sees it: the `ChatBridge` row, with `configJson` read (decrypted) and parsed.
#[derive(Clone, Debug, PartialEq)]
pub struct BridgeInfo {
    pub chat_bridge_id: String,
    pub type_enum_id: String,
    pub adapter_name: String,
    pub name: String,
    pub config: serde_json::Value,
}

/// What an adapter supports. An operation it does not support is refused before the local change, with the reason
/// code `bridgeUnsupported`, and the screens leave its action out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub edit: bool,
    pub delete: bool,
    pub reaction: bool,
    /// The destination dedupes a send by its idempotency key, so an attempt whose outcome was lost is sent again; else
    /// it ends uncertain.
    pub idempotent: bool,
    /// Sends a node makes to the bridge a minute; 0 for no limit.
    pub sends_per_minute: u32,
    /// How far the network keeps a message from others: the room's E2EE label comes from it (plans/archive/Comms-Messaging.md
    /// §6.2, §6.3).
    pub encryption: Encryption,
    /// The most outside numbers a group text has (an SMS provider's group MMS: Telnyx 8); 0 when the network carries no
    /// group texts, and a group room on it then refuses to send (`Sms.js`, the adapter).
    pub group_max: u32,
    /// The most bytes of files one message carries on the network (an SMS provider's MMS limit, `maxMediaBytes`); 0 for
    /// no limit the adapter knows. The composer fits a compressed photo under it (plans/archive/Comms-Messaging.md §18.3 phase 21).
    pub media_max_bytes: i64,
    /// The network proves who sent a message (a mesh direct message from a registered key), so a chat command may be
    /// taken from it (plans/archive/Chat-Mesh.md §4.5, docs/tools/Chat-Commands.md). False for a network whose sender
    /// can be forged or is a shared channel: SMS, GroupMe, any channel. The default is false.
    pub sender_verified: bool,
    /// The most characters of text one message carries on the network; 0 for no limit the adapter knows. A chat
    /// command's answer is cut to it, with `more` for the rest.
    pub text_max: u32,
    /// The adapter carries relay origin marks (plans/archive/Chat-Mesh.md §4.13, [`RelayMark`]): it sends a relayed
    /// message's [`DeliveryRequest::relay_mark`] and its input's marks are read. Only an adapter whose network rooms
    /// other servers relay too (a mesh channel) says so; for any other a mark is neither sent nor read, so a person
    /// cannot append one to keep a message from this server. The default is false.
    pub relay_marks: bool,
}

/// Where a bridge's webhook signature is checked when an edge node takes the network's requests (plans/archive/Edge-Node.md
/// §5.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WebhookVerification {
    /// On the edge node, with what the bridge's replicated copy holds (Telnyx's Ed25519 public key): the edge node
    /// queues only a request it verified.
    #[default]
    Edge,
    /// On the local node, which holds the secret the network signs with (an HMAC under an auth token or a webhook
    /// secret, never replicated): the edge node checks only that `signature_header` is there, the size and a rate cap,
    /// and queues the raw request with its URL; the local node verifies it before it applies it and drops one that
    /// fails. Its [`ChatBridgeAdapter::verify_webhook`] then checks only, at the request's `now_millis` (when it came)
    /// and against its URL ([`webhook_public_url`]), and keeps no replay state: a queued item is verified again on each
    /// try, and the queue dedupes by the event id.
    Core { signature_header: &'static str },
    /// As [`WebhookVerification::Core`], for a network that sends no signature but posts to a URL with a secret in its
    /// query (BlueBubbles' webhooks, which the adapter registers as `...?secret=<webhookSecret>`): the edge node checks
    /// only that the query parameter `parameter` is there, the size and the rate caps, and queues the request with its
    /// URL; the local node's [`ChatBridgeAdapter::verify_webhook`] compares it.
    CoreQuery { parameter: &'static str },
}

/// A network's encryption, as its adapter knows it. A bridged room is never end-to-end encrypted on this server: the
/// bridge reads its messages to pass them on, whatever the network does after.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encryption {
    /// None: the network and its providers read every message (SMS and MMS). An adapter that says nothing says this.
    #[default]
    None,
    /// None, and the adapter says so of its network: it has no end-to-end encryption at all (GroupMe). The room's label
    /// names the network; [`Encryption::None`] alone may be an adapter that said nothing.
    NoneByNetwork,
    /// In transit only (TLS to and between servers): the provider and the network's servers read it.
    Transport,
    /// End to end on the network, decrypted by the bridge on this server and encrypted again (WhatsApp through a bridge).
    BridgeDecrypted,
    /// End to end through the bridge, which never holds the keys (a Matrix room that stays encrypted; none yet).
    EndToEnd,
}

impl Encryption {
    /// Its name in `get#BridgeCapabilities` and the room's bridges (`encryption`).
    pub fn as_str(self) -> &'static str {
        match self {
            Encryption::None => "None",
            Encryption::NoneByNetwork => "NoneByNetwork",
            Encryption::Transport => "Transport",
            Encryption::BridgeDecrypted => "BridgeDecrypted",
            Encryption::EndToEnd => "EndToEnd",
        }
    }
}

/// What a delivery carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryKind {
    Message,
    Edit,
    Reaction,
    /// A delete of a message, or of a reaction (`reaction_key` set).
    Redaction,
}

/// A file of a message that goes out with it (an MMS picture): its `ChatAttachment`. An adapter that sends files by
/// address gives the network [`media_url`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryAttachment {
    pub chat_attachment_id: String,
    pub file_name: Option<String>,
    pub content_type: Option<String>,
    pub file_size: Option<i64>,
}

/// One delivery attempt.
#[derive(Clone, Debug)]
pub struct DeliveryRequest {
    /// Empty for a direct send (`send#BridgeDirect`), which has no delivery: its `idempotency_key` names it.
    pub chat_bridge_delivery_id: String,
    /// The same on every attempt of this delivery.
    pub idempotency_key: String,
    pub chat_room_id: String,
    pub event_seq: i64,
    pub external_room_id: String,
    /// The provider's conversation the mapping is kept as (`ChatRoomBridge.externalThreadId`: a Twilio Conversation of a
    /// group text), once the adapter stored one (`ChatBridgeServices.store#MappingThread`).
    pub external_thread_id: Option<String>,
    pub kind: DeliveryKind,
    /// The text (a message, the new text of an edit), plain.
    pub text: Option<String>,
    /// The same as safe HTML, as the room keeps it.
    pub html: Option<String>,
    pub sender_name: Option<String>,
    /// The local user who sent it (none for an external actor's event); an adapter checks its own sending rules by it.
    pub sender_user_id: Option<String>,
    /// The short label of the sender's network (`XMPP`, `SMS`) when they are on another bridge than this one: a
    /// relayed message names them by [`DeliveryRequest::sender_label`] (plans/archive/Chat-Mesh.md §4.13).
    pub origin_network: Option<String>,
    /// The origin mark of a message relayed from another bridge (`q7kab2.m3xdf5`, [`RelayMark`]), only for an adapter
    /// that declares [`Capabilities::relay_marks`], to carry in its network's metadata, else by
    /// [`DeliveryRequest::with_relay_mark`]; none for a local user's message.
    pub relay_mark: Option<String>,
    /// The message's files, in order.
    pub attachments: Vec<DeliveryAttachment>,
    /// The network's id of the message an edit, reaction or delete is about (of the reaction a reaction delete takes
    /// back).
    pub target_remote_id: Option<String>,
    /// The network's id of the message a message replies to (the event's `replyToEventSeq`), when it reached or came
    /// from this bridge; none otherwise, and the reply then goes as a plain message (iMessage's inline reply through the
    /// Private API, plans/archive/Comms-Messaging2.md §5).
    pub reply_to_remote_id: Option<String>,
    pub reaction_key: Option<String>,
    /// A rich message's cards and suggestions (the event's `content.rich`, plans/archive/Comms-Messaging.md §18.3 phase 13), for
    /// an adapter that sends them (business RCS); `text` and `html` are its fallback, which every other adapter sends.
    pub rich: Option<serde_json::Value>,
    /// A location message's place (the event's `content.location`: `latitude`, `longitude`, `label`, `address`;
    /// plans/archive/Comms-Messaging.md §18.3 phase 20), for an adapter that sends one (Sinch RCS); `text` is its words with the
    /// map link, which every other adapter sends. Only with both coordinates.
    pub location: Option<serde_json::Value>,
    /// The message's words when its files cannot go (a sticker's "Sticker 👍"; a message's own text): sent alone in
    /// their place when the adapter refuses the files ([`FILE_REFUSALS`]), plans/archive/Comms-Messaging.md §18.3 phase 20.
    pub text_form: Option<String>,
    /// A poll's question and how many options it has (the event's `content.poll` and its `ChatPollOption` rows), for an
    /// adapter that sends a short stub in place of the poll (the mesh's `[poll: <question>? (3 options)]`,
    /// plans/archive/Chat-Mesh.md CM16); the others send `text` as before.
    pub poll: Option<PollSummary>,
    /// Whether a message goes as RCS only on an RCS bridge (plans/archive/Comms-Messaging2.md §1): the message's own choice
    /// (the event's `content.rcsOnly`), else its room's (`ChatRoom.rcsOnly` Y or N); none leaves it to the bridge's
    /// `smsFallback`. Every other adapter ignores it.
    pub rcs_only: Option<bool>,
    /// This attempt's number, from 1.
    pub attempt: i64,
}

/// A poll as a delivery names it: its question and the count of its options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PollSummary {
    pub question: String,
    pub options: usize,
}

/// The reason codes of an adapter that refuses a message's files, not its words (too large, too many, none taken): the
/// message then goes as its [`DeliveryRequest::text_form`] alone, when it has one.
pub const FILE_REFUSALS: [&str; 5] = [
    "mediaTooLarge",
    "tooManyFiles",
    "mmsNotSetUp",
    "filesUnsupported",
    "noFiles",
];

/// The same request with its words in place of its files, when the adapter refused the files and the message has words.
pub fn words_instead(request: &DeliveryRequest, outcome: &DeliveryOutcome) -> Option<DeliveryRequest> {
    let DeliveryOutcome::Failed { reason_code, .. } = outcome else {
        return None;
    };
    let words = request
        .text_form
        .as_deref()
        .map(str::trim)
        .filter(|words| !words.is_empty())?;
    if request.attachments.is_empty() || !FILE_REFUSALS.contains(&reason_code.as_str()) {
        return None;
    }
    Some(DeliveryRequest {
        text: Some(words.to_string()),
        html: None,
        attachments: Vec::new(),
        rich: None,
        ..request.clone()
    })
}

/// The outcome of an attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeliveryOutcome {
    /// The network took it; its id there.
    Accepted { remote_event_id: String },
    /// A failure worth trying again. `not_connected` marks the bridge not connected until a send gets through.
    Retry { error: String, not_connected: bool },
    /// A failure that another attempt would not change, with its reason code.
    Failed { reason_code: String, error: String },
    /// The attempt may or may not have reached the network, and it cannot tell.
    Uncertain { error: String },
    /// Not sent: something it needs is not ready yet (its files are on their way to the edge node). Tried again after
    /// `retry_after_ms`, and the attempt is not counted.
    Wait { error: String, retry_after_ms: i64 },
}

/// When a delivery that answered [`DeliveryOutcome::Retry`] is tried again, and how often: an adapter's own
/// ([`ChatBridgeAdapter::retry_schedule`]), [`RetrySchedule::DEFAULT`] unless it says otherwise. A mesh radio out of
/// range comes back in hours or days, so its schedule is longer (plans/archive/Chat-Mesh.md §4.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetrySchedule {
    /// The waits in milliseconds after each failed attempt, the first after the first; the last repeats.
    pub backoff: &'static [i64],
    /// Attempts of a row in all, before it fails (`attempts`).
    pub max_attempts: i64,
}

impl RetrySchedule {
    /// [`BACKOFF`] and [`MAX_ATTEMPTS`]: 5 s, 30 s, 2 min, 10 min, 30 min, then an hour, 8 attempts in all.
    pub const DEFAULT: RetrySchedule = RetrySchedule {
        backoff: &BACKOFF,
        max_attempts: MAX_ATTEMPTS,
    };

    /// The wait after failed attempt `attempt` (from 1).
    pub fn wait_after(&self, attempt: i64) -> i64 {
        let at = usize::try_from(attempt - 1).unwrap_or(0);
        self.backoff
            .get(at)
            .or_else(|| self.backoff.last())
            .copied()
            .unwrap_or(60_000)
    }
}

impl Default for RetrySchedule {
    fn default() -> Self {
        RetrySchedule::DEFAULT
    }
}

/// What [`ChatBridgeAdapter::webhook_event_id`] names of a verified webhook request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebhookEventKey {
    /// The network's id of the event; a repeat of the event has the same.
    pub event_id: String,
    /// What the event is ordered with (their number), when it has one.
    pub conversation: Option<String>,
}

/// A network adapter. See the module notes.
pub trait ChatBridgeAdapter: Send + Sync {
    /// The name a `ChatBridge` row selects it by (`adapterName`, else the network's enumeration code).
    fn name(&self) -> &str;
    fn capabilities(&self, bridge: &BridgeInfo) -> Capabilities;
    /// Connect the bridge on this node. An error marks it not connected, with the error as its last error, and it is
    /// tried again after a wait, or at once when the bridge changed.
    fn start(&self, bridge: &BridgeInfo) -> Result<(), String> {
        let _ = bridge;
        Ok(())
    }
    /// Whether the adapter keeps the bridge's status itself (a connection of its own, which only the node holding it
    /// knows the outcome of): then a [`Self::start`] that succeeds does not mark the bridge connected. The default is
    /// false.
    fn keeps_status(&self) -> bool {
        false
    }
    /// Whether a bridge with an owner signs in to its network with that person's own account: it is held while their
    /// account here is closed, its session signed out, and goes on when the account is opened again.
    fn signs_in_as_owner(&self) -> bool {
        false
    }
    /// Disconnect it (disabled, or the server stopping).
    fn stop(&self, chat_bridge_id: &str) {
        let _ = chat_bridge_id;
    }
    fn deliver(&self, bridge: &BridgeInfo, request: &DeliveryRequest) -> DeliveryOutcome;
    /// When a delivery that answered [`DeliveryOutcome::Retry`] is tried again, and how many attempts it has. The
    /// default is [`RetrySchedule::DEFAULT`] ([`BACKOFF`], [`MAX_ATTEMPTS`]).
    fn retry_schedule(&self) -> RetrySchedule {
        RetrySchedule::DEFAULT
    }
    /// A request to the bridge's webhook route (`/channels/{chatBridgeId}/webhook` on the host, [`webhook`]): the raw
    /// body, read within its bound, and the headers. The adapter checks the network's signature over the raw bytes
    /// before it parses anything, then hands what came to `ChatBridgeServices.ingest#Event`. Called on a request worker
    /// in a fresh context; the default answers as a request with no signature ([`WebhookResponse::not_signed`]: the
    /// network sends no webhooks).
    fn webhook(&self, bridge: &BridgeInfo, request: &WebhookRequest) -> WebhookResponse {
        let _ = (bridge, request);
        WebhookResponse::not_signed()
    }
    /// The signature step of [`Self::webhook`] alone, for a disabled bridge: None when the request is the network's,
    /// else the refusal [`Self::webhook`] would give. A disabled bridge then answers 503 only to its network, and to
    /// anyone else as an unknown bridge does, so bridge ids cannot be probed. The default refuses every request.
    fn verify_webhook(&self, bridge: &BridgeInfo, request: &WebhookRequest) -> Option<WebhookResponse> {
        let _ = (bridge, request);
        Some(WebhookResponse::not_signed())
    }
    /// Where [`Self::verify_webhook`] runs behind an edge node: there, with the bridge's replicated copy (the default),
    /// or on the local node, for a network that signs with a secret the edge node never holds.
    fn webhook_verification(&self) -> WebhookVerification {
        WebhookVerification::Edge
    }
    /// Whether this node holds what [`Self::verify_webhook`] needs for the bridge (its key or secret, a configuration
    /// that was read): an error names what is missing. A local node keeps a queued request it cannot check
    /// (`apply#EdgeWebhook` answers `retryLater`) rather than refusing it as forged.
    ///
    /// # Errors
    ///
    /// Returns what the check lacks.
    fn webhook_verifiable(&self, bridge: &BridgeInfo) -> Result<(), String> {
        let _ = bridge;
        Ok(())
    }
    /// The answer an edge node gives the network for a request it queued (2xx) or refused for its rate (429), in the
    /// network's shape (Twilio wants TwiML). Any other answer, an unsigned request's above all, is left as it is. The
    /// default leaves it.
    fn edge_answer(&self, bridge: &BridgeInfo, response: WebhookResponse) -> WebhookResponse {
        let _ = bridge;
        response
    }
    /// The network's id of the event a request [`Self::verify_webhook`] passed, and what orders it with others (their
    /// number), for an edge node that queues it for its local node (plans/archive/Edge-Node.md §5.4): the id is the queue
    /// item's idempotency key, so a repeat is dropped. None when the request names no event; the default names none,
    /// and an edge node then refuses the request.
    fn webhook_event_id(&self, bridge: &BridgeInfo, request: &WebhookRequest) -> Option<WebhookEventKey> {
        let _ = (bridge, request);
        None
    }
    /// The work of [`Self::webhook`] after its signature and replay checks: what a local node does with a request its
    /// edge node verified and queued, with the transport-verified mark set (`apply#EdgeWebhook`). A 2xx answer is
    /// applied; 409, 429 and 503 wait for another try, not counted; any other is a refusal of the item. The default
    /// applies nothing (501).
    fn apply_webhook(&self, bridge: &BridgeInfo, request: &WebhookRequest) -> WebhookResponse {
        let _ = (bridge, request);
        WebhookResponse::text(501, "this network's webhooks are not applied from a queue")
    }
    /// The bytes of a file a message from the network names (`ChatBridgeServices.store#BridgeMedia`), up to
    /// `max_bytes`. The default fetches nothing.
    ///
    /// # Errors
    ///
    /// Returns why the file could not be fetched.
    fn fetch_media(&self, bridge: &BridgeInfo, url: &str, max_bytes: u64) -> Result<FetchedMedia, String> {
        let _ = (bridge, url, max_bytes);
        Err("this network's files are not fetched".to_string())
    }
    /// Show the other side of `external_room_id` that a user of ours is typing (`send#BridgeTyping`, a network that
    /// has a typing indicator: business RCS). Nothing is kept or retried. The default sends nothing.
    ///
    /// # Errors
    ///
    /// Returns why the indicator was not sent; the caller logs it and goes on.
    fn typing(&self, bridge: &BridgeInfo, external_room_id: &str) -> Result<(), String> {
        let _ = (bridge, external_room_id);
        Ok(())
    }
    /// Tell the other side of `external_room_id` that a user of ours read their message `remote_event_id` (the network's
    /// id of their latest message, asked only once the user's read marker reached it, since a network's receipt may
    /// name no message and mark all of theirs read: `send#BridgeRead`, a network whose business sender may send read
    /// receipts: Sinch's RCS). Nothing is kept or retried. The default sends nothing.
    ///
    /// # Errors
    ///
    /// Returns why the receipt was not sent; the caller logs it and goes on.
    fn read(&self, bridge: &BridgeInfo, external_room_id: &str, remote_event_id: &str) -> Result<(), String> {
        let _ = (bridge, external_room_id, remote_event_id);
        Ok(())
    }
    /// Delete a content the adapter made at the network for a send (`ChatBridgeDelivery.providerContentId`: a Twilio
    /// Content resource of a rich message), once its message is done or by the daily sweep (`clean#ProviderContent`).
    /// One the network no longer has is deleted. The default has none to delete.
    ///
    /// # Errors
    ///
    /// Returns why it was not deleted: it is kept for the next sweep.
    fn delete_content(&self, bridge: &BridgeInfo, content_id: &str) -> Result<(), String> {
        let _ = (bridge, content_id);
        Ok(())
    }
    /// The contents the adapter made at its network for sends before `before_millis`, as the network lists them (ours by
    /// their name), for the daily sweep to delete those no delivery keeps (`clean#ProviderContent`). The default has
    /// none.
    ///
    /// # Errors
    ///
    /// Returns why they could not be read; the sweep logs it and goes on.
    fn orphan_contents(&self, bridge: &BridgeInfo, before_millis: i64) -> Result<Vec<String>, String> {
        let _ = (bridge, before_millis);
        Ok(Vec::new())
    }
    /// What the network's provider knows of an outside number (a paid number lookup: its line type, carrier and caller
    /// name), for the spam filter (`ChatBridgeServices.lookup#BridgeNumber`, plans/archive/Comms-Messaging.md §18.3 phase 11).
    /// `Ok(None)` when the adapter has no lookup, the default.
    ///
    /// # Errors
    ///
    /// Returns why the lookup failed.
    fn lookup_number(&self, bridge: &BridgeInfo, number: &str) -> Result<Option<NumberLookup>, String> {
        let _ = (bridge, number);
        Ok(None)
    }
}

/// What a provider's number lookup answered ([`ChatBridgeAdapter::lookup_number`]); each part as the provider names it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NumberLookup {
    /// The kind of line: `mobile`, `landline`, `nonFixedVoip`, ...
    pub line_type: Option<String>,
    pub carrier_name: Option<String>,
    pub caller_name: Option<String>,
}

/// The adapters of a factory: the linked crates' ([`crate::extension::Extension::chat_bridge_adapters`]) and those
/// added with [`register_adapter`].
#[derive(Default)]
struct Adapters {
    linked_read: AtomicBool,
    by_name: RwLock<HashMap<String, Arc<dyn ChatBridgeAdapter>>>,
}

fn adapters(factory: &ExecutionContextFactory) -> Arc<Adapters> {
    let adapters = factory.extension(|_| Adapters::default());
    if !adapters.linked_read.swap(true, Ordering::SeqCst) {
        let mut map = write(&adapters.by_name);
        for extension in crate::extension::linked() {
            for adapter in (extension.chat_bridge_adapters)() {
                map.entry(adapter.name().to_string()).or_insert(adapter);
            }
        }
    }
    adapters
}

/// Add an adapter to this factory, replacing one of the same name.
pub fn register_adapter(factory: &ExecutionContextFactory, adapter: Arc<dyn ChatBridgeAdapter>) {
    let adapters = adapters(factory);
    write(&adapters.by_name).insert(adapter.name().to_string(), adapter);
}

fn adapter_named(factory: &ExecutionContextFactory, name: &str) -> Option<Arc<dyn ChatBridgeAdapter>> {
    read(&adapters(factory).by_name).get(name).cloned()
}

// ---- helpers ----

pub(super) fn text_of(row: &EntityValue, field: &str) -> Option<String> {
    row.get(field)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

pub(super) fn int_of(row: &EntityValue, field: &str) -> Option<i64> {
    match row.get(field)? {
        Value::I32(n) => Some(i64::from(*n)),
        Value::I64(n) => Some(*n),
        Value::Null => None,
        other => to_plain_string(other).trim().parse().ok(),
    }
}

pub(super) fn millis_of(row: &EntityValue, field: &str) -> Option<i64> {
    match row.get(field)? {
        Value::Timestamp(stamp) => Some(stamp.as_millisecond()),
        Value::I64(n) => Some(*n),
        Value::Null => None,
        other => to_plain_string(other).trim().parse().ok(),
    }
}

pub(super) fn param(parameters: &BTreeMap<String, Value>, key: &str) -> Option<String> {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

pub(super) fn stamp(millis: i64) -> Value {
    crate::user::stamp_value(millis)
}

pub(super) fn now_millis() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

pub(super) fn current_factory() -> Option<Arc<ExecutionContextFactory>> {
    ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
}

/// Run `body` in a transaction of its own on the database of `entity`, taken back when it fails.
///
/// # Errors
///
/// The body's error, or the transaction's.
pub fn force_new<T>(
    facade: &EntityFacade,
    entity: &str,
    body: impl FnOnce() -> Result<T, LibError>,
) -> Result<T, LibError> {
    facade
        .transactions_for(entity)?
        .run(TransactionAttribute::ForceNew, None, body)
}

fn bridge_info(row: &EntityValue) -> BridgeInfo {
    let config = text_of(row, "configJson")
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(serde_json::Value::Null);
    BridgeInfo {
        chat_bridge_id: text_of(row, "chatBridgeId").unwrap_or_default(),
        type_enum_id: text_of(row, "typeEnumId").unwrap_or_default(),
        adapter_name: text_of(row, "adapterName").unwrap_or_default(),
        name: text_of(row, "name").unwrap_or_default(),
        config,
    }
}

/// The bridge `bridge_id` as its adapter sees it (`configJson` read and parsed), with its status: for an adapter's
/// own thread (a network's push connection), which reads its bridge again between its waits. None when there is no
/// such bridge.
///
/// # Errors
///
/// When the row cannot be read.
pub fn bridge_row(facade: &EntityFacade, bridge_id: &str) -> Result<Option<(BridgeInfo, String)>, LibError> {
    Ok(facade
        .find(BRIDGE)?
        .eq("chatBridgeId", Value::string(bridge_id))
        .disable_authz()
        .one()?
        .map(|row| (bridge_info(&row), text_of(&row, "statusId").unwrap_or_default())))
}

/// Keep a bridge's status from an adapter's own thread: connected, or not connected with `error` as its last error. A
/// disabled bridge stays disabled; the same connected status again writes nothing.
pub fn note_status(facade: &EntityFacade, bridge_id: &str, connected: bool, error: Option<&str>) {
    note_status_as_of(facade, bridge_id, connected, error, None);
}

/// [`note_status`] with the status as of `as_of` (Unix milliseconds) where that is not now: an adapter that catches up
/// from when it was last connected keeps that time so.
pub fn note_status_as_of(
    facade: &EntityFacade,
    bridge_id: &str,
    connected: bool,
    error: Option<&str>,
    as_of: Option<i64>,
) {
    let status = if connected { "CbsConnected" } else { "CbsNotConnected" };
    let now = now_millis();
    set_status_as_of(facade, bridge_id, status, error, (as_of.unwrap_or(now), now));
}

/// What the adapter of bridge `bridge_id` supports, for a caller that has the bridge's id only (a chat command's
/// origin): None when there is no such bridge or no adapter of it in this build.
///
/// # Errors
///
/// When the bridge's row cannot be read.
pub(super) fn capabilities_of(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    bridge_id: &str,
) -> Result<Option<Capabilities>, LibError> {
    let Some(row) = facade
        .find(BRIDGE)?
        .eq("chatBridgeId", Value::string(bridge_id))
        .disable_authz()
        .one()?
    else {
        return Ok(None);
    };
    let info = bridge_info(&row);
    Ok(adapter_of(factory, facade, &info).map(|adapter| adapter.capabilities(&info)))
}

/// The adapter of a bridge: its `adapterName`, else its network's enumeration code.
fn adapter_of(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    bridge: &BridgeInfo,
) -> Option<Arc<dyn ChatBridgeAdapter>> {
    if !bridge.adapter_name.is_empty() {
        return adapter_named(factory, &bridge.adapter_name);
    }
    let code = facade
        .find("moqui.basic.Enumeration")
        .and_then(|find| {
            find.eq("enumId", Value::string(&bridge.type_enum_id))
                .disable_authz()
                .one()
        })
        .ok()
        .flatten()
        .and_then(|row| text_of(&row, "enumCode"))?;
    adapter_named(factory, &code)
}

// ---- local actors ----

/// `get#LocalActors`: the `ChatActor` of each user of `userIdList`, made when missing. Out: `actorMap` userId to
/// chatActorId.
fn get_local_actors(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let users = super::shell::user_ids(parameters.get("userIdList"));
    let actors = local_actors(facade, &users)?;
    let map: moqui_lib::object::ValueMap = actors
        .into_iter()
        .map(|(user, actor)| (user, Value::string(actor)))
        .collect();
    Ok(BTreeMap::from([("actorMap".to_string(), Value::Map(map))]))
}

/// The actor of each user: a local user's actor id is its userId, so the row is made when missing with one
/// create-or-update (an insert that another transaction's insert of the same row does not fail), in the caller's
/// transaction.
///
/// # Errors
///
/// Returns an error when the actors cannot be read or written, or a user's id is an external actor's.
pub fn local_actors(facade: &EntityFacade, users: &[String]) -> Result<IndexMap<String, String>, LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut out = IndexMap::default();
    let mut found: HashMap<String, Option<String>> = HashMap::new();
    for chunk in users.chunks(500) {
        let rows = facade
            .find(ACTOR)?
            .condition(Condition::is_in(
                "chatActorId",
                chunk.iter().map(Value::string).collect(),
            ))
            .disable_authz()
            .list()?;
        for row in rows.values() {
            if let Some(actor) = text_of(row, "chatActorId") {
                found.insert(actor, text_of(row, "userId"));
            }
        }
    }
    for user in users {
        match found.get(user) {
            Some(Some(owner)) if owner == user => {}
            Some(_) => {
                return Err(LibError::new(format!(
                    "Chat actor {user} is not the actor of user {user}"
                )));
            }
            None => {
                let mut row = facade.make_value(ACTOR)?;
                row.set("chatActorId", Value::string(user));
                row.set("kindEnumId", Value::string("CakLocal"));
                row.set("userId", Value::string(user));
                row.set("createdDate", stamp(now_millis()));
                row.create_or_update(facade)?;
            }
        }
        out.insert(user.clone(), user.clone());
    }
    Ok(out)
}

// ---- tokens ----

fn sha256_hex(text: &str) -> String {
    sha2::Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `check#BridgeToken`: whether `token` is the inbound token of bridge `chatBridgeId` (its SHA-256 against the row's
/// `inboundTokenHash`, compared in constant time). A bridge with no hash takes no token. Out: `valid`, and
/// `tokenHash` when `hashOnly` (for storing a new token).
fn check_bridge_token(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let token = param(parameters, "token").unwrap_or_default();
    if parameters
        .get("hashOnly")
        .is_some_and(|value| to_plain_string(value) == "true")
    {
        return Ok(BTreeMap::from([(
            "tokenHash".to_string(),
            Value::string(sha256_hex(&token)),
        )]));
    }
    let bridge_id = param(parameters, "chatBridgeId").unwrap_or_default();
    let stored = facade
        .find(BRIDGE)?
        .eq("chatBridgeId", Value::string(&bridge_id))
        .disable_authz()
        .one()?
        .and_then(|row| text_of(&row, "inboundTokenHash"));
    let valid = match stored {
        Some(stored) if !token.is_empty() => {
            let given = sha256_hex(&token);
            given.len() == stored.len()
                && given
                    .bytes()
                    .zip(stored.to_ascii_lowercase().bytes())
                    .fold(0u8, |acc, (a, b)| acc | (a ^ b))
                    == 0
        }
        _ => false,
    };
    Ok(BTreeMap::from([("valid".to_string(), Value::Bool(valid))]))
}

// ---- capabilities ----

/// `get#BridgeCapabilities`: for each bridge of `chatBridgeIdList`, `{edit, delete, reaction, idempotent, encryption,
/// groupTexts, groupMax, adapter}` (`adapter` false when this build has no adapter for it: then nothing is supported,
/// and its encryption is `None`; `groupMax` 0 and `groupTexts` false for a network without group texts); and
/// `adapterMap`, each name of `adapterNameList` to whether this build has that adapter (Settings › Chat's iMessage,
/// plans/archive/Comms-Messaging2.md §5).
fn get_bridge_capabilities(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let ids = super::shell::user_ids(parameters.get("chatBridgeIdList"));
    let factory = current_factory().ok_or_else(|| LibError::new("no execution context"))?;
    let mut map = IndexMap::default();
    for id in ids {
        let Some(row) = facade
            .find(BRIDGE)?
            .eq("chatBridgeId", Value::string(&id))
            .disable_authz()
            .one()?
        else {
            continue;
        };
        let info = bridge_info(&row);
        let adapter = adapter_of(&factory, facade, &info);
        let caps = adapter
            .as_ref()
            .map(|adapter| adapter.capabilities(&info))
            .unwrap_or_default();
        let entry: moqui_lib::object::ValueMap = [
            ("edit", Value::Bool(caps.edit)),
            ("delete", Value::Bool(caps.delete)),
            ("reaction", Value::Bool(caps.reaction)),
            ("idempotent", Value::Bool(caps.idempotent)),
            ("encryption", Value::string(caps.encryption.as_str())),
            ("groupTexts", Value::Bool(caps.group_max > 0)),
            ("groupMax", Value::I64(i64::from(caps.group_max))),
            ("mediaMaxBytes", Value::I64(caps.media_max_bytes)),
            ("senderVerified", Value::Bool(caps.sender_verified)),
            ("textMax", Value::I64(i64::from(caps.text_max))),
            ("adapter", Value::Bool(adapter.is_some())),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect();
        map.insert(id, Value::Map(entry));
    }
    let names = super::shell::user_ids(parameters.get("adapterNameList"));
    let adapters: moqui_lib::object::ValueMap = names
        .into_iter()
        .map(|name| {
            let built = adapter_named(&factory, &name).is_some();
            (name, Value::Bool(built))
        })
        .collect();
    Ok(BTreeMap::from([
        ("capabilityMap".to_string(), Value::Map(map)),
        ("adapterMap".to_string(), Value::Map(adapters)),
    ]))
}

/// `lookup#BridgeNumber`: what the provider of bridge `chatBridgeId` knows of `phoneNumber` (its adapter's
/// [`ChatBridgeAdapter::lookup_number`]): `lineType`, `carrierName`, `callerName`; or `reasonCode` `notSupported` (no
/// adapter, or one with no lookup) or `failed` (with `error`). Never an error of its own, so the spam filter goes on
/// without an answer.
fn lookup_bridge_number(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let factory = current_factory().ok_or_else(|| LibError::new("no execution context"))?;
    let bridge_id = param(parameters, "chatBridgeId").unwrap_or_default();
    let number = param(parameters, "phoneNumber").unwrap_or_default();
    let reason = |code: &str, error: Option<String>| {
        let mut out = BTreeMap::from([("reasonCode".to_string(), Value::string(code))]);
        if let Some(error) = error {
            out.insert("error".to_string(), Value::string(error));
        }
        Ok(out)
    };
    if bridge_id.is_empty() || number.is_empty() {
        return reason("notSupported", None);
    }
    let Some(row) = facade
        .find(BRIDGE)?
        .eq("chatBridgeId", Value::string(&bridge_id))
        .disable_authz()
        .one()?
    else {
        return reason("notSupported", None);
    };
    let info = bridge_info(&row);
    let Some(adapter) = adapter_of(&factory, facade, &info) else {
        return reason("notSupported", None);
    };
    match std::panic::catch_unwind(AssertUnwindSafe(|| adapter.lookup_number(&info, &number))) {
        Ok(Ok(Some(found))) => {
            let mut out = BTreeMap::new();
            for (key, value) in [
                ("lineType", found.line_type),
                ("carrierName", found.carrier_name),
                ("callerName", found.caller_name),
            ] {
                if let Some(value) = value {
                    out.insert(key.to_string(), Value::string(value));
                }
            }
            Ok(out)
        }
        Ok(Ok(None)) => reason("notSupported", None),
        Ok(Err(error)) => reason("failed", Some(error)),
        Err(_) => reason("failed", Some("the adapter failed".to_string())),
    }
}

// ---- the worker ----

/// This node's worker: whether it runs, what wakes it, the bridges it started, and the sends of the last minute per
/// bridge.
#[derive(Default)]
struct Worker {
    started: AtomicBool,
    /// Any bridge exists (seen at start or on a wake): the worker then also looks once a minute.
    active: AtomicBool,
    wake: Mutex<bool>,
    signal: Condvar,
    state: Mutex<WorkerState>,
    /// The bridges being worked and those that wait for a thread.
    jobs: Mutex<jobs::Jobs>,
    /// The worker thread, joined by [`shutdown`].
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// Wakes [`renew_while_running`], with `state`: a send began, or the worker stopped.
    renewing: Condvar,
}

#[derive(Default)]
struct WorkerState {
    started_bridges: HashSet<String>,
    /// The bridges whose adapter would not start: when the next try is.
    refused_starts: HashMap<String, RefusedStart>,
    /// The deliveries being sent, each with its attempt: their leases are renewed.
    sending: HashMap<String, i64>,
    /// The worker stopped: no lease is renewed any more.
    stopped: bool,
    sends: HashMap<String, VecDeque<i64>>,
    cleaned: Option<i64>,
    /// When the provider's contents were last swept ([`provider::sweep_contents`]).
    contents_cleaned: Option<i64>,
    /// The room a bridge's last job sent for when its time was up: the next one begins after it ([`in_turn`]).
    last_rooms: HashMap<String, String>,
}

/// A start an adapter refused.
struct RefusedStart {
    /// The bridge as it was: a changed one is tried at once.
    bridge: BridgeInfo,
    times: usize,
    next: i64,
}

/// The time deliveries are worked at: the clock's, or a test's.
#[derive(Clone, Copy)]
struct Clock(Option<i64>);

impl Clock {
    fn now(self) -> i64 {
        self.0.unwrap_or_else(now_millis)
    }
}

fn worker(factory: &ExecutionContextFactory) -> Arc<Worker> {
    factory.extension(|_| Worker::default())
}

/// Whether this node's worker runs.
fn is_started(factory: &ExecutionContextFactory) -> bool {
    worker(factory).started.load(Ordering::SeqCst)
}

/// Wake this node's worker (a new delivery row committed, or a retry).
pub fn wake(factory: &ExecutionContextFactory) {
    let worker = worker(factory);
    worker.active.store(true, Ordering::SeqCst);
    *lock(&worker.wake) = true;
    worker.signal.notify_all();
}

/// `wake#BridgeDelivery`: wake the worker once the caller's transaction commits (at once outside one; nothing on a
/// rollback).
fn wake_bridge_delivery(
    _parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let Some(factory) = current_factory() else {
        return Ok(BTreeMap::new());
    };
    let weak = Arc::downgrade(&factory);
    let send = move || {
        if let Some(factory) = weak.upgrade() {
            wake(&factory);
        }
    };
    match facade.default_transactions() {
        Ok(tx) if tx.in_transaction() => {
            if let Err(err) = tx.on_commit(send) {
                tracing::warn!("Could not wait for the commit to wake the chat bridge worker: {err}");
                wake(&factory);
            }
        }
        _ => send(),
    }
    Ok(BTreeMap::new())
}

/// Start this node's worker thread, once (the host calls it after the cluster starts, so leases name the instance).
/// Its first round runs at once: the rows a crash left.
pub fn start(factory: &Arc<ExecutionContextFactory>) {
    if factory.entity().is_none() {
        return;
    }
    let state = worker(factory);
    if state.started.swap(true, Ordering::SeqCst) {
        return;
    }
    // a server that takes admin commands over a mesh says so (plans/archive/Chat-Mesh.md §4.6)
    super::mesh_admin::log_at_start(factory);
    if let Some(facade) = factory.entity() {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        fill_webhook_keys(&facade);
    }
    let weak: Weak<ExecutionContextFactory> = Arc::downgrade(factory);
    let (renewed, renewer) = (Weak::clone(&weak), Arc::clone(&state));
    let spawned = std::thread::Builder::new()
        .name("moqui-chat-lease".to_string())
        .spawn(framework_thread(move || renew_while_running(&renewed, &renewer)));
    if let Err(error) = spawned {
        tracing::error!("the leases of long chat deliveries are not renewed: {error}");
    }
    let spawned = std::thread::Builder::new()
        .name("moqui-chat-bridge".to_string())
        .spawn(framework_thread(move || {
            // when the last look was; none before the first
            let mut looked: Option<Instant> = None;
            loop {
                // The factory is held only for a round, not while waiting, so a stopped server releases it.
                let worker = {
                    let Some(factory) = weak.upgrade() else {
                        return;
                    };
                    if factory.is_shutting_down() {
                        stop_all(&factory);
                        return;
                    }
                    worker(&factory)
                };
                if let Some(at) = looked {
                    let woken = {
                        let guard = lock(&worker.wake);
                        let (mut guard, _) = worker
                            .signal
                            .wait_timeout_while(guard, SWEEP, |woken| !*woken)
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        std::mem::take(&mut *guard)
                    };
                    let due = woken || worker.active.load(Ordering::SeqCst) && at.elapsed() >= SWEEP;
                    if !due {
                        continue;
                    }
                }
                looked = Some(Instant::now());
                let Some(factory) = weak.upgrade() else {
                    return;
                };
                if factory.is_shutting_down() {
                    stop_all(&factory);
                    return;
                }
                in_context(&factory, |facade| {
                    if let Err(error) = give_out(&factory, facade) {
                        tracing::error!("the chat bridge round failed: {error}");
                    }
                });
            }
        }));
    match spawned {
        Ok(handle) => *lock(&state.thread) = Some(handle),
        Err(error) => tracing::error!("the chat bridge worker did not start: {error}"),
    }
}

/// Wake this node's worker to stop its adapters and end, and wait for it. The factory calls it as it shuts down.
pub(crate) fn shutdown(factory: &ExecutionContextFactory) {
    let worker = worker(factory);
    let Some(handle) = lock(&worker.thread).take() else {
        return;
    };
    *lock(&worker.wake) = true;
    worker.signal.notify_all();
    if handle.thread().id() != std::thread::current().id() && handle.join().is_err() {
        tracing::error!("the chat bridge worker panicked");
    }
}

/// Stop the adapters, once the sends that run are done or [`STOP_WAIT`] is over; one that still runs then is logged, as
/// whether its message goes out is not known.
fn stop_all(factory: &ExecutionContextFactory) {
    let worker = worker(factory);
    let until = Instant::now() + STOP_WAIT;
    while !lock(&worker.jobs).is_idle() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    let (started, cut): (Vec<String>, Vec<String>) = {
        let mut state = lock(&worker.state);
        state.stopped = true;
        let cut = state.sending.keys().cloned().collect();
        (state.started_bridges.drain().collect(), cut)
    };
    worker.renewing.notify_all();
    if !cut.is_empty() {
        tracing::warn!(
            "the server stops while chat deliveries {} are being sent: one whose network cannot tell a repeat ends \
             uncertain at the next start, the others are sent again",
            cut.join(", ")
        );
    }
    let Some(facade) = factory.entity() else {
        return;
    };
    for id in started {
        let row = facade
            .find(BRIDGE)
            .and_then(|find| find.eq("chatBridgeId", Value::string(&id)).disable_authz().one());
        if let Ok(Some(row)) = row {
            let info = bridge_info(&row);
            if let Some(adapter) = adapter_of(factory, &facade, &info) {
                adapter.stop(&id);
            }
        }
    }
}

/// What a round did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoundReport {
    /// Rows the network took.
    pub sent: usize,
    /// Rows that failed for good or ended uncertain.
    pub failed: usize,
    /// Rows tried that will be tried again.
    pub retried: usize,
    /// Rows held back: a rate limit, a disabled bridge, no adapter, a lease of another worker, a wait.
    pub waiting: usize,
}

/// `run#BridgeDeliveries`: one round now (or at `nowMillis`, a test's clock). Out: sent, failed, retried, waiting.
fn run_bridge_deliveries(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let factory = current_factory().ok_or_else(|| LibError::new("no execution context"))?;
    let now = param(parameters, "nowMillis").and_then(|text| text.parse::<i64>().ok());
    let report = round_at(&factory, facade, Clock(now))?;
    let as_value = |count: usize| Value::I64(i64::try_from(count).unwrap_or(i64::MAX));
    Ok(BTreeMap::from([
        ("sent".to_string(), as_value(report.sent)),
        ("failed".to_string(), as_value(report.failed)),
        ("retried".to_string(), as_value(report.retried)),
        ("waiting".to_string(), as_value(report.waiting)),
    ]))
}

pub(super) fn node_id(factory: &ExecutionContextFactory) -> String {
    crate::cluster::instance_id(factory).unwrap_or_else(|| format!("node-{}", std::process::id()))
}

/// Run `work` in a context of its own, as the system.
fn in_context(factory: &Arc<ExecutionContextFactory>, work: impl FnOnce(&EntityFacade)) {
    let Some(facade) = factory.entity() else {
        return;
    };
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    work(&facade);
}

/// Renew the leases of the sends that run, every [`RENEW`], until the worker stops: on this thread alone, so nothing else
/// the node does, however long it takes, lets one run out. It waits while nothing is sent.
fn renew_while_running(factory: &Weak<ExecutionContextFactory>, worker: &Worker) {
    loop {
        let sending = {
            let state = lock(&worker.state);
            // a send that began a moment ago has its whole lease; with none, look now and then whether the server is gone
            let (state, _) = worker
                .renewing
                .wait_timeout_while(state, SWEEP, |state| !state.stopped && state.sending.is_empty())
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let sending = !state.sending.is_empty();
            let (state, _) = worker
                .renewing
                .wait_timeout_while(state, RENEW, |state| !state.stopped && sending)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.stopped {
                return;
            }
            sending
        };
        let Some(factory) = factory.upgrade() else {
            return;
        };
        if sending {
            in_context(&factory, |facade| renew_leases(&factory, facade));
        }
    }
}

/// Go on with the leases of the deliveries being sent, which take longer than a lease on a slow network.
fn renew_leases(factory: &ExecutionContextFactory, facade: &EntityFacade) {
    let sending: Vec<(String, i64)> = lock(&worker(factory).state)
        .sending
        .iter()
        .map(|(id, attempt)| (id.clone(), *attempt))
        .collect();
    let node = node_id(factory);
    for (delivery_id, attempt) in sending {
        let renewed = force_new(facade, DELIVERY, || {
            facade
                .find(DELIVERY)?
                .eq("chatBridgeDeliveryId", Value::string(&delivery_id))
                .eq("statusId", Value::string(PENDING))
                .eq("attemptCount", Value::I64(attempt))
                .eq("leaseOwner", Value::string(&node))
                .disable_authz()
                .update_all([("leaseExpireDate".to_string(), stamp(now_millis() + LEASE_MILLIS))])
        });
        if let Err(error) = renewed {
            tracing::error!("the lease of chat delivery {delivery_id} was not renewed: {error}");
        }
    }
}

/// The bridges, as a round reads them.
fn read_bridges(
    factory: &ExecutionContextFactory,
    worker: &Worker,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Bridge>, LibError> {
    let rows = facade.find(BRIDGE)?.disable_authz().list()?;
    let mut bridges: Vec<Bridge> = rows.values().iter().map(Bridge::of).collect();
    note_held(factory, facade, &mut bridges)?;
    let bridges: BTreeMap<String, Bridge> = bridges
        .into_iter()
        .map(|bridge| (bridge.info.chat_bridge_id.clone(), bridge))
        .collect();
    if !bridges.is_empty() {
        worker.active.store(true, Ordering::SeqCst);
    }
    Ok(bridges)
}

/// Note which of `bridges` are held: those that sign in with their person's own account
/// ([`ChatBridgeAdapter::signs_in_as_owner`]) while that person's account here is closed.
fn note_held(factory: &ExecutionContextFactory, facade: &EntityFacade, bridges: &mut [Bridge]) -> Result<(), LibError> {
    let mut own: Vec<&mut Bridge> = bridges
        .iter_mut()
        .filter(|bridge| {
            !bridge.owner.is_empty()
                && adapter_of(factory, facade, &bridge.info).is_some_and(|adapter| adapter.signs_in_as_owner())
        })
        .collect();
    if own.is_empty() {
        return Ok(());
    }
    let closed = crate::user::closed_accounts(facade, own.iter().map(|bridge| bridge.owner.clone()).collect())?;
    for bridge in &mut own {
        bridge.held = closed.contains(&bridge.owner);
    }
    Ok(())
}

/// Whether the bridge of `row` takes part in nothing now: disabled, or held. One whose person's account cannot be read
/// does not either.
fn is_stopped(factory: &ExecutionContextFactory, facade: &EntityFacade, row: &EntityValue) -> bool {
    let mut bridge = [Bridge::of(row)];
    if let Err(error) = note_held(factory, facade, &mut bridge) {
        tracing::error!(
            "the account of the person of chat bridge {} was not read: {error}",
            bridge[0].info.chat_bridge_id
        );
        return true;
    }
    bridge[0].stopped()
}

/// The bridges of `rows` (with their `ownerUserId`) but those whose person's account is closed: what an adapter that
/// signs in with its person's own account ([`ChatBridgeAdapter::signs_in_as_owner`]) keeps a session for.
///
/// # Errors
///
/// When the accounts cannot be read.
pub fn of_open_accounts(facade: &EntityFacade, rows: Vec<EntityValue>) -> Result<Vec<EntityValue>, LibError> {
    let owner = |row: &EntityValue| text_of(row, "ownerUserId").unwrap_or_default();
    let owners: BTreeSet<String> = rows.iter().map(owner).filter(|owner| !owner.is_empty()).collect();
    if owners.is_empty() {
        return Ok(rows);
    }
    let closed = crate::user::closed_accounts(facade, owners)?;
    Ok(rows.into_iter().filter(|row| !closed.contains(&owner(row))).collect())
}

/// The mappings with a pending row, by their bridge: every bridge's, or `bridge_id`'s.
fn pending_mappings(
    facade: &EntityFacade,
    bridge_id: Option<&str>,
) -> Result<BTreeMap<String, BTreeSet<String>>, LibError> {
    let mut mappings: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut find = facade.find(DELIVERY)?.eq("statusId", Value::string(PENDING));
    if let Some(bridge_id) = bridge_id {
        find = find.eq("chatBridgeId", Value::string(bridge_id));
    }
    let rows = find
        .select_field("chatBridgeId")
        .select_field("chatRoomBridgeId")
        .disable_authz()
        .list()?;
    for row in rows.values() {
        if let Some(mapping) = text_of(row, "chatRoomBridgeId") {
            let bridge = text_of(row, "chatBridgeId").unwrap_or_default();
            mappings.entry(bridge).or_default().insert(mapping);
        }
    }
    Ok(mappings)
}

/// What a round does besides the bridges' own work: the inbound batches left waiting
/// (`ChatBridgeServices.process#PendingInbound`), the files of messages, and the cleanups.
fn work_waiting(factory: &ExecutionContextFactory, facade: &EntityFacade, worker: &Worker, now: i64) {
    if let Err(error) = super::shell::call_tolerant(
        "org.moqui.chat.ChatBridgeServices.process#PendingInbound",
        &BTreeMap::from([("nowMillis".to_string(), Value::I64(now))]),
    ) {
        tracing::error!("the chat bridges' waiting input could not be worked: {error}");
    }
    // messages that wait for their files: those a stop left, or another node's whose lease ran out
    if let Some(factory) = current_factory() {
        files::wake(&factory);
    }
    clean(factory, worker, facade, now);
    // the queued webhooks refused since the last line, logged even once refusals stop
    edge::log_refused(factory, now);
}

/// The worker's round: work what waits, and give each bridge with work (a start, a stop, a pending row) to a thread.
///
/// # Errors
///
/// Returns an error when the bridges or the deliveries cannot be read.
fn give_out(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade) -> Result<(), LibError> {
    let worker = worker(factory);
    let bridges = read_bridges(factory, &worker, facade)?;
    if !bridges.is_empty() {
        work_waiting(factory, facade, &worker, now_millis());
    }
    let pending = pending_mappings(facade, None)?;
    {
        let state = lock(&worker.state);
        let mut jobs = lock(&worker.jobs);
        for (id, bridge) in &bridges {
            let started = state.started_bridges.contains(id);
            if started == bridge.stopped() || bridge.held != bridge.held_said || pending.contains_key(id) {
                jobs.ask(id, &bridge.owner);
            }
        }
        for gone in pending.keys().filter(|id| !bridges.contains_key(*id)) {
            jobs.ask(gone, "");
        }
    }
    start_threads(factory, &worker);
    Ok(())
}

/// Start a thread for each bridge that may be worked now, as many as there may be.
fn start_threads(factory: &Arc<ExecutionContextFactory>, worker: &Worker) {
    while let Some(first) = {
        let job = lock(&worker.jobs).next_for_new_thread();
        job
    } {
        let weak = Arc::downgrade(factory);
        let job = first.clone();
        let started = factory.spawn_background("moqui-chat-send", move || {
            let mut next = Some(first);
            while let Some(job) = next.take() {
                let Some(factory) = weak.upgrade() else {
                    return;
                };
                if !factory.is_shutting_down() {
                    work_job(&factory, &job.bridge_id);
                    next = lock(&self::worker(&factory).jobs).next_for_thread();
                } else {
                    lock(&self::worker(&factory).jobs).done(&job.bridge_id, Duration::ZERO, false);
                }
            }
        });
        if let Err(error) = started {
            tracing::error!("chat bridge {} waits for a thread: {error}", job.bridge_id);
            lock(&worker.jobs).not_started(job);
            return;
        }
    }
}

/// Work bridge `bridge_id` on this thread: its adapter's start or stop, then its due deliveries.
fn work_job(factory: &Arc<ExecutionContextFactory>, bridge_id: &str) {
    let mut worked = Worked::default();
    let run = AssertUnwindSafe(|| {
        in_context(factory, |facade| {
            let result = work_bridge(factory, facade, bridge_id, &mut worked);
            if let Err(error) = result {
                tracing::error!("chat bridge {bridge_id} could not be worked: {error}");
            }
        });
    });
    if std::panic::catch_unwind(run).is_err() {
        tracing::error!("the work of chat bridge {bridge_id} panicked");
    }
    let report = &worked.report;
    if report.sent > 0 || report.failed > 0 {
        tracing::debug!(
            "chat bridge {bridge_id}: {} sent, {} failed, {} waiting",
            report.sent,
            report.failed,
            report.waiting
        );
    }
    lock(&worker(factory).jobs).done(bridge_id, worked.longest, worked.more);
}

fn work_bridge(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    bridge_id: &str,
    worked: &mut Worked,
) -> Result<(), LibError> {
    let worker = worker(factory);
    let bridge = facade
        .find(BRIDGE)?
        .eq("chatBridgeId", Value::string(bridge_id))
        .disable_authz()
        .one()?
        .map(|row| Bridge::of(&row));
    let bridge = match bridge {
        Some(bridge) => {
            let mut read = [bridge];
            note_held(factory, facade, &mut read)?;
            let [bridge] = read;
            Some(bridge)
        }
        None => None,
    };
    let clock = Clock(None);
    if let Some(bridge) = &bridge {
        // said whether or not its next start is due
        say_held(facade, bridge);
        let start_due = lock(&worker.state)
            .refused_starts
            .get(bridge_id)
            .is_none_or(|refused| refused.next <= clock.now() || refused.bridge != bridge.info);
        if start_due || bridge.stopped() {
            let at = Instant::now();
            lifecycle(factory, facade, &worker, bridge, clock.now());
            worked.longest = at.elapsed();
        }
    }
    let mappings = pending_mappings(facade, Some(bridge_id))?
        .remove(bridge_id)
        .unwrap_or_default();
    let last = lock(&worker.state).last_rooms.remove(bridge_id);
    let mappings = in_turn(mappings, last.as_deref());
    let until = Instant::now() + JOB_TIME;
    let cut_at = deliver_mappings(factory, facade, bridge.as_ref(), &mappings, clock, Some(until), worked);
    if let Some(room) = cut_at {
        lock(&worker.state).last_rooms.insert(bridge_id.to_string(), room);
    }
    Ok(())
}

/// `mappings` in the order a job works them: from the one after `last`, where the job before ran out of time, round to
/// it, so each room has its turn however much waits in the others.
fn in_turn(mappings: BTreeSet<String>, last: Option<&str>) -> Vec<String> {
    let Some(last) = last else {
        return mappings.into_iter().collect();
    };
    let (before, after): (Vec<String>, Vec<String>) =
        mappings.into_iter().partition(|mapping| mapping.as_str() <= last);
    after.into_iter().chain(before).collect()
}

/// What a bridge's work did.
#[derive(Default)]
struct Worked {
    report: RoundReport,
    /// Its longest call: a start or a send.
    longest: Duration,
    /// Rows are left that could go now.
    more: bool,
}

/// One whole round at `now` on the caller's thread: start the bridges' adapters on this node, work what waits, then
/// send the due deliveries, a bridge after the other. Each bridge, batch and row is on its own: one that fails is logged
/// and the rest go on; a bridge the worker is at is left to it.
///
/// # Errors
///
/// Returns an error when the bridges or the deliveries cannot be read.
pub fn round(factory: &ExecutionContextFactory, facade: &EntityFacade, now: i64) -> Result<RoundReport, LibError> {
    round_at(factory, facade, Clock(Some(now)))
}

fn round_at(factory: &ExecutionContextFactory, facade: &EntityFacade, clock: Clock) -> Result<RoundReport, LibError> {
    let worker = worker(factory);
    let bridges = read_bridges(factory, &worker, facade)?;
    for (id, bridge) in &bridges {
        if lock(&worker.jobs).begin(id, &bridge.owner) {
            say_held(facade, bridge);
            lifecycle(factory, facade, &worker, bridge, clock.now());
            lock(&worker.jobs).done(id, Duration::ZERO, false);
        }
    }
    if !bridges.is_empty() {
        work_waiting(factory, facade, &worker, clock.now());
    }
    let mut worked = Worked::default();
    for (id, mappings) in pending_mappings(facade, None)? {
        let owner = bridges.get(&id).map_or("", |bridge| bridge.owner.as_str());
        if !lock(&worker.jobs).begin(&id, owner) {
            worked.report.waiting += mappings.len();
            continue;
        }
        let mappings = in_turn(mappings, None);
        deliver_mappings(factory, facade, bridges.get(&id), &mappings, clock, None, &mut worked);
        lock(&worker.jobs).done(&id, Duration::ZERO, false);
    }
    // a bridge asked for meanwhile waits for a thread, which the worker starts
    if is_started(factory) && !lock(&worker.jobs).is_empty() {
        wake(factory);
    }
    Ok(worked.report)
}

/// Send the due rows of a bridge's `mappings`, each worked from its oldest, until `until`; `bridge` is none for rows
/// whose bridge is gone. The answer is the mapping last sent for when the time was up.
fn deliver_mappings(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    bridge: Option<&Bridge>,
    mappings: &[String],
    clock: Clock,
    until: Option<Instant>,
    worked: &mut Worked,
) -> Option<String> {
    let node = node_id(factory);
    let mut last = None;
    for mapping in mappings {
        for sent in 0..=PER_MAPPING {
            if factory.is_shutting_down() {
                return None;
            }
            if until.is_some_and(|until| Instant::now() >= until) {
                worked.more = true;
                return last;
            }
            if sent == PER_MAPPING {
                worked.more = true;
                break;
            }
            last = Some(mapping.clone());
            let at = Instant::now();
            let step = oldest_pending(facade, mapping).and_then(|row| match row {
                Some(row) => deliver_head(factory, facade, bridge, &row, &node, clock).map(Some),
                None => Ok(None),
            });
            worked.longest = worked.longest.max(at.elapsed());
            match step {
                Ok(None) => break,
                Ok(Some(Step::Sent)) => worked.report.sent += 1,
                Ok(Some(Step::Done)) => worked.report.failed += 1,
                Ok(Some(Step::Retry)) => {
                    worked.report.retried += 1;
                    break;
                }
                Ok(Some(Step::Hold)) => {
                    worked.report.waiting += 1;
                    break;
                }
                Err(error) => {
                    tracing::error!("a chat delivery of mapping {mapping} could not be worked: {error}");
                    break;
                }
            }
        }
    }
    None
}

fn oldest_pending(facade: &EntityFacade, mapping: &str) -> Result<Option<EntityValue>, LibError> {
    Ok(facade
        .find(DELIVERY)?
        .eq("chatRoomBridgeId", Value::string(mapping))
        .eq("statusId", Value::string(PENDING))
        .order_by("eventSeq", false)
        .limit(1)
        .disable_authz()
        .list()?
        .values()
        .first()
        .cloned())
}

/// Start an active bridge's adapter on this node once (stop a disabled or held one), keeping its status: not connected
/// with the error when its adapter is missing or will not start, or the bridge is held.
fn lifecycle(factory: &ExecutionContextFactory, facade: &EntityFacade, worker: &Worker, bridge: &Bridge, now: i64) {
    let (info, status, last_error) = (&bridge.info, bridge.status.as_str(), bridge.last_error.as_deref());
    let started = lock(&worker.state).started_bridges.contains(&info.chat_bridge_id);
    let adapter = adapter_of(factory, facade, info);
    if bridge.stopped() {
        if started {
            if let Some(adapter) = adapter {
                adapter.stop(&info.chat_bridge_id);
            }
            lock(&worker.state).started_bridges.remove(&info.chat_bridge_id);
        }
        if bridge.held_unsaid() {
            tracing::info!(
                "chat bridge {} is held: its person's account is closed",
                info.chat_bridge_id
            );
            set_status(facade, &info.chat_bridge_id, "CbsNotConnected", Some(HELD), now);
        }
        return;
    }
    if started {
        return;
    }
    let keeps_status = adapter.as_ref().is_some_and(|adapter| adapter.keeps_status());
    let outcome = match adapter {
        None => Err(format!(
            "No chat bridge adapter {} in this build",
            if info.adapter_name.is_empty() {
                &info.type_enum_id
            } else {
                &info.adapter_name
            }
        )),
        Some(adapter) => match std::panic::catch_unwind(AssertUnwindSafe(|| adapter.start(info))) {
            Ok(result) => result,
            Err(_) => Err("the adapter failed to start".to_string()),
        },
    };
    match outcome {
        Ok(()) => {
            {
                let mut state = lock(&worker.state);
                state.refused_starts.remove(&info.chat_bridge_id);
                state.started_bridges.insert(info.chat_bridge_id.clone());
            }
            // an adapter that keeps the status itself writes the real outcome of its connection
            if !keeps_status {
                set_status(facade, &info.chat_bridge_id, "CbsConnected", None, now);
            }
        }
        Err(error) => {
            refused_start(worker, info, now);
            // the same failure again (it is tried after each wait) is not logged or written again
            if status != "CbsNotConnected" || last_error != Some(error.as_str()) {
                tracing::warn!("chat bridge {} did not start: {error}", info.chat_bridge_id);
                set_status(facade, &info.chat_bridge_id, "CbsNotConnected", Some(&error), now);
            }
        }
    }
}

/// Keep when the adapter of bridge `info`, which just would not start, is tried again.
fn refused_start(worker: &Worker, info: &BridgeInfo, now: i64) {
    let mut state = lock(&worker.state);
    let times = state
        .refused_starts
        .get(&info.chat_bridge_id)
        .filter(|refused| refused.bridge == *info)
        .map_or(0, |refused| refused.times + 1);
    let wait = START_WAITS[times.min(START_WAITS.len() - 1)];
    let refused = RefusedStart {
        bridge: info.clone(),
        times,
        next: now + wait,
    };
    state.refused_starts.insert(info.chat_bridge_id.clone(), refused);
}

/// Keep a bridge's status (and its last error), unless it is disabled or already so.
fn set_status(facade: &EntityFacade, bridge_id: &str, status: &str, error: Option<&str>, now: i64) {
    set_status_as_of(facade, bridge_id, status, error, (now, now));
}

fn set_status_as_of(
    facade: &EntityFacade,
    bridge_id: &str,
    status: &str,
    error: Option<&str>,
    (as_of, now): (i64, i64),
) {
    let result = force_new(facade, BRIDGE, || {
        let mut fields = vec![
            ("statusId".to_string(), Value::string(status)),
            ("lastStatusDate".to_string(), stamp(as_of)),
        ];
        if let Some(error) = error {
            fields.push(("lastError".to_string(), Value::string(error)));
            fields.push(("lastErrorDate".to_string(), stamp(now)));
        }
        let mut find = facade
            .find(BRIDGE)?
            .eq("chatBridgeId", Value::string(bridge_id))
            .condition(Condition::or(vec![
                Condition::is_null("statusId"),
                Condition::not_equals("statusId", Value::string("CbsDisabled")),
            ]));
        if error.is_none() {
            find = find.condition(Condition::or(vec![
                Condition::is_null("statusId"),
                Condition::not_equals("statusId", Value::string(status)),
            ]));
        }
        find.disable_authz().update_all(fields)
    });
    if let Err(error) = result {
        tracing::error!("Could not keep the status of chat bridge {bridge_id}: {error}");
    }
}

/// Keep whether `bridge` is held in its row, when that does not say so yet; an edge node's copy has it too
/// (`chat_bridge_edge`).
fn say_held(facade: &EntityFacade, bridge: &Bridge) {
    let (bridge_id, held) = (&bridge.info.chat_bridge_id, bridge.held);
    if held == bridge.held_said {
        return;
    }
    let result = force_new(facade, BRIDGE, || {
        facade
            .find(BRIDGE)?
            .eq("chatBridgeId", Value::string(bridge_id))
            .disable_authz()
            .update_all([("held".to_string(), Value::string(if held { "Y" } else { "N" }))])
    });
    if let Err(error) = result {
        tracing::error!("Could not keep whether chat bridge {bridge_id} is held: {error}");
    }
}

/// Remove the inbound batches done more than 30 days ago, once an hour, and the provider's contents sends left, once a
/// day. A keyword's once-only mark (`signal:`) stays as long as the opt-out it set, so a signed copy posted again
/// later is a duplicate still (SEC-COM-90).
fn clean(factory: &ExecutionContextFactory, worker: &Worker, facade: &EntityFacade, now: i64) {
    {
        let mut state = lock(&worker.state);
        if state.cleaned.is_some_and(|at| now - at < 3_600_000) {
            return;
        }
        state.cleaned = Some(now);
    }
    let result = force_new(facade, "moqui.chat.ChatBridgeInbound", || {
        facade
            .find("moqui.chat.ChatBridgeInbound")?
            .eq("statusId", Value::string("CbiDone"))
            .condition(Condition::less("receivedDate", stamp(now - 30 * 86_400_000)))
            .condition(Condition::not_like("transactionId", Value::string("signal:%")))
            .disable_authz()
            .delete_all()
    });
    if let Err(error) = result {
        tracing::error!("Could not remove the old chat bridge batches: {error}");
    }
    // the queued webhooks refused here, kept as long as a batch (replayable until then: replay#RefusedWebhooks)
    let result = force_new(facade, edge::REFUSED, || {
        facade
            .find(edge::REFUSED)?
            .condition(Condition::less("refusedDate", stamp(now - 30 * 86_400_000)))
            .disable_authz()
            .delete_all()
    });
    if let Err(error) = result {
        tracing::error!("Could not remove the old refused chat bridge webhooks: {error}");
    }
    // the provider's contents a send left (a receipt that never came), once a day
    let due = {
        let mut state = lock(&worker.state);
        let due = !state.contents_cleaned.is_some_and(|at| now - at < 86_400_000);
        if due {
            state.contents_cleaned = Some(now);
        }
        due
    };
    if due {
        provider::sweep_contents(factory, facade, now);
    }
}

/// A bridge as a round reads it.
struct Bridge {
    info: BridgeInfo,
    status: String,
    last_error: Option<String>,
    /// The person whose bridge it is; empty for the deployment's.
    owner: String,
    /// It signs in with its person's own account, and theirs here is closed ([`note_held`]).
    held: bool,
    /// Its row says it is held.
    held_said: bool,
    sends_per_minute: Option<u32>,
}

impl Bridge {
    fn of(row: &EntityValue) -> Bridge {
        Bridge {
            info: bridge_info(row),
            status: text_of(row, "statusId").unwrap_or_default(),
            last_error: text_of(row, "lastError"),
            owner: text_of(row, "ownerUserId").unwrap_or_default(),
            held: false,
            held_said: text_of(row, "held").as_deref() == Some("Y"),
            sends_per_minute: int_of(row, "sendsPerMinute").and_then(|n| u32::try_from(n).ok()),
        }
    }

    /// Nothing is sent and no session is kept: disabled, or held.
    fn stopped(&self) -> bool {
        self.held || self.status == "CbsDisabled"
    }

    /// Held, and its status does not say so yet.
    fn held_unsaid(&self) -> bool {
        self.held
            && self.status != "CbsDisabled"
            && (self.status != "CbsNotConnected" || self.last_error.as_deref() != Some(HELD))
    }
}

enum Step {
    /// The network took it.
    Sent,
    /// Failed for good, or uncertain: the next row of the mapping may go.
    Done,
    /// Will be tried again later: the mapping waits.
    Retry,
    /// Not sent now (rate limit, disabled, no adapter, held by another worker, not due).
    Hold,
}

/// Work the oldest pending row of a mapping of `bridge`, or of one that is gone.
fn deliver_head(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    bridge: Option<&Bridge>,
    row: &EntityValue,
    node: &str,
    clock: Clock,
) -> Result<Step, LibError> {
    let worker = worker(factory);
    let now = clock.now();
    let delivery_id = text_of(row, "chatBridgeDeliveryId").unwrap_or_default();
    let attempts = int_of(row, "attemptCount").unwrap_or(0);
    if millis_of(row, "nextAttemptDate").is_some_and(|at| at > now)
        || (text_of(row, "leaseOwner").is_some() && millis_of(row, "leaseExpireDate").is_some_and(|at| at > now))
    {
        return Ok(Step::Hold);
    }
    let bridge_id = text_of(row, "chatBridgeId").unwrap_or_default();
    let Some(bridge) = bridge else {
        finish(
            facade,
            &delivery_id,
            attempts,
            FAILED,
            Some("bridgeGone"),
            Some("The bridge is gone"),
            None,
            now,
        )?;
        return Ok(Step::Done);
    };
    let info = &bridge.info;
    // a disabled or held bridge, or one whose start failed this round (its settings are refused, SEC-COM-88), holds its
    // rows
    if bridge.stopped() || !lock(&worker.state).started_bridges.contains(&bridge_id) {
        return Ok(Step::Hold);
    }
    let Some(adapter) = adapter_of(factory, facade, info) else {
        return Ok(Step::Hold);
    };
    let caps = adapter.capabilities(info);
    let limit = bridge.sends_per_minute.unwrap_or(caps.sends_per_minute);
    if limit > 0 {
        let mut state = lock(&worker.state);
        let sends = state.sends.entry(bridge_id.clone()).or_default();
        while sends.front().is_some_and(|at| now - at >= 60_000) {
            sends.pop_front();
        }
        if sends.len() >= limit as usize {
            return Ok(Step::Hold);
        }
    }
    // the request: what the event carries, and the network's id of what it is about
    let room_id = text_of(row, "chatRoomId").unwrap_or_default();
    let seq = int_of(row, "eventSeq").unwrap_or(0);
    let mapping = facade
        .find(MAPPING)?
        .eq(
            "chatRoomBridgeId",
            Value::string(text_of(row, "chatRoomBridgeId").unwrap_or_default()),
        )
        .disable_authz()
        .one()?;
    let Some(mapping) = mapping.filter(|mapping| text_of(mapping, "thruDate").is_none()) else {
        finish(
            facade,
            &delivery_id,
            attempts,
            FAILED,
            Some("mappingGone"),
            Some("The room is no longer mapped"),
            None,
            now,
        )?;
        push_state(&room_id, seq);
        return Ok(Step::Done);
    };
    let event = facade
        .find(EVENT)?
        .eq("chatRoomId", Value::string(&room_id))
        .eq("eventSeq", Value::I64(seq))
        .disable_authz()
        .one()?;
    let Some(event) = event else {
        finish(
            facade,
            &delivery_id,
            attempts,
            FAILED,
            Some("eventGone"),
            Some("The message is gone"),
            None,
            now,
        )?;
        return Ok(Step::Done);
    };
    let request = match request_of(facade, row, &mapping, &event, &bridge_id)? {
        Ok(request) => request,
        Err((reason, text)) => {
            finish(
                facade,
                &delivery_id,
                attempts,
                FAILED,
                Some(&reason),
                Some(&text),
                None,
                now,
            )?;
            return Ok(Step::Done);
        }
    };
    // what the adapter does not carry is not sent (an inbound edit relayed to a network without edits)
    let supported = match request.kind {
        DeliveryKind::Message => true,
        DeliveryKind::Edit => caps.edit,
        DeliveryKind::Reaction => caps.reaction,
        DeliveryKind::Redaction if request.reaction_key.is_some() => caps.reaction,
        DeliveryKind::Redaction => caps.delete,
    };
    if !supported {
        finish(
            facade,
            &delivery_id,
            attempts,
            FAILED,
            Some("bridgeUnsupported"),
            Some("This network does not carry it"),
            None,
            now,
        )?;
        push_state(&room_id, seq);
        return Ok(Step::Done);
    }
    // an earlier attempt whose lease ran out with no outcome was lost (a crash): sent again only where it dedupes
    let lost = text_of(row, "leaseOwner").is_some();
    if lost && !caps.idempotent {
        finish(
            facade,
            &delivery_id,
            attempts,
            UNCERTAIN,
            Some("lostInFlight"),
            Some("An attempt was cut off and this network cannot tell whether it arrived"),
            None,
            now,
        )?;
        push_state(&room_id, seq);
        return Ok(Step::Done);
    }
    if factory.is_shutting_down() {
        return Ok(Step::Hold);
    }
    // read FOR UPDATE and checked in one transaction: an entity update_all reads and then writes by key, so two members
    // could both claim (plans/archive/Edge-Node2.md §4.4, as the edge queue's claim)
    let claimed = force_new(facade, DELIVERY, || {
        let row = facade
            .find(DELIVERY)?
            .eq("chatBridgeDeliveryId", Value::string(&delivery_id))
            .use_cache(false)
            .for_update(true)
            .disable_authz()
            .one()?;
        let Some(mut row) = row else { return Ok(0) };
        let free = row
            .get("leaseExpireDate")
            .and_then(crate::user::value_millis)
            .is_none_or(|until| until <= now);
        let attempt_count = row
            .get("attemptCount")
            .map(moqui_lib::object::to_plain_string)
            .and_then(|count| count.split('.').next().and_then(|whole| whole.parse::<i64>().ok()))
            .unwrap_or(0);
        let pending = row.get("statusId").map(moqui_lib::object::to_plain_string).as_deref() == Some(PENDING);
        if !pending || attempt_count != attempts || !free {
            return Ok(0);
        }
        row.set("attemptCount", Value::I64(attempts + 1));
        row.set("leaseOwner", Value::string(node));
        row.set("leaseExpireDate", stamp(now + LEASE_MILLIS));
        row.set("lastAttemptDate", stamp(now));
        row.update(facade)?;
        Ok(1)
    })?;
    if claimed == 0 {
        return Ok(Step::Hold);
    }
    if limit > 0 {
        lock(&worker.state)
            .sends
            .entry(bridge_id.clone())
            .or_default()
            .push_back(now);
    }
    let request = DeliveryRequest {
        attempt: attempts + 1,
        ..request
    };
    // its lease is renewed while the send runs (with the clock's time only: a test's stands still)
    let _sending = clock
        .0
        .is_none()
        .then(|| Sending::new(&worker, &delivery_id, attempts + 1));
    let Ok(outcome) = std::panic::catch_unwind(AssertUnwindSafe(|| adapter.deliver(info, &request))) else {
        // taken as a crash: the row keeps its lease and goes again once it runs out
        tracing::error!(
            "the chat bridge adapter {} failed on delivery {delivery_id}",
            adapter.name()
        );
        return Ok(Step::Retry);
    };
    // its files refused (too large for a text, too many, none taken): its words alone, when it has some (phase 20)
    let outcome = match words_instead(&request, &outcome) {
        Some(words) => {
            tracing::info!(
                "delivery {delivery_id}: the adapter {} refused its files ({outcome:?}); its words go alone",
                adapter.name()
            );
            match std::panic::catch_unwind(AssertUnwindSafe(|| adapter.deliver(info, &words))) {
                Ok(again) => again,
                Err(_) => {
                    tracing::error!(
                        "the chat bridge adapter {} failed on delivery {delivery_id}",
                        adapter.name()
                    );
                    return Ok(Step::Retry);
                }
            }
        }
        None => outcome,
    };
    let attempt = attempts + 1;
    let now = clock.now();
    let step = match outcome {
        DeliveryOutcome::Accepted { remote_event_id } => {
            finish(
                facade,
                &delivery_id,
                attempt,
                ACCEPTED,
                None,
                None,
                Some(&remote_event_id),
                now,
            )?;
            record_external(facade, &room_id, seq, &bridge_id, &mapping, &remote_event_id, now);
            set_status(facade, &bridge_id, "CbsConnected", None, now);
            Step::Sent
        }
        DeliveryOutcome::Retry { error, not_connected } => {
            if not_connected {
                set_status(facade, &bridge_id, "CbsNotConnected", Some(&error), now);
            }
            let schedule = adapter.retry_schedule();
            if attempt >= schedule.max_attempts {
                finish(
                    facade,
                    &delivery_id,
                    attempt,
                    FAILED,
                    Some("attempts"),
                    Some(&error),
                    None,
                    now,
                )?;
                Step::Done
            } else {
                let wait = schedule.wait_after(attempt);
                force_new(facade, DELIVERY, || {
                    // only while the row is still this attempt's (see finish)
                    facade
                        .find(DELIVERY)?
                        .eq("chatBridgeDeliveryId", Value::string(&delivery_id))
                        .eq("statusId", Value::string(PENDING))
                        .eq("attemptCount", Value::I64(attempt))
                        .disable_authz()
                        .update_all([
                            ("lastError".to_string(), Value::string(&error)),
                            ("nextAttemptDate".to_string(), stamp(now + wait)),
                            ("leaseOwner".to_string(), Value::Null),
                            ("leaseExpireDate".to_string(), Value::Null),
                        ])
                })?;
                Step::Retry
            }
        }
        DeliveryOutcome::Failed { reason_code, error } => {
            finish(
                facade,
                &delivery_id,
                attempt,
                FAILED,
                Some(&reason_code),
                Some(&error),
                None,
                now,
            )?;
            Step::Done
        }
        DeliveryOutcome::Wait { error, retry_after_ms } => {
            force_new(facade, DELIVERY, || {
                // the attempt goes back: only while the row is still this attempt's (see finish)
                facade
                    .find(DELIVERY)?
                    .eq("chatBridgeDeliveryId", Value::string(&delivery_id))
                    .eq("statusId", Value::string(PENDING))
                    .eq("attemptCount", Value::I64(attempt))
                    .disable_authz()
                    .update_all([
                        ("attemptCount".to_string(), Value::I64(attempts)),
                        ("lastError".to_string(), Value::string(&error)),
                        ("nextAttemptDate".to_string(), stamp(now + retry_after_ms.max(1_000))),
                        ("leaseOwner".to_string(), Value::Null),
                        ("leaseExpireDate".to_string(), Value::Null),
                    ])
            })?;
            Step::Retry
        }
        DeliveryOutcome::Uncertain { error } => {
            finish(
                facade,
                &delivery_id,
                attempt,
                UNCERTAIN,
                Some("uncertain"),
                Some(&error),
                None,
                now,
            )?;
            Step::Done
        }
    };
    if !matches!(step, Step::Retry) {
        push_state(&room_id, seq);
    }
    Ok(step)
}

/// A delivery being sent, whose lease the worker renews until this is dropped.
struct Sending<'a> {
    worker: &'a Worker,
    delivery_id: &'a str,
}

impl<'a> Sending<'a> {
    fn new(worker: &'a Worker, delivery_id: &'a str, attempt: i64) -> Sending<'a> {
        lock(&worker.state).sending.insert(delivery_id.to_string(), attempt);
        worker.renewing.notify_all();
        Sending { worker, delivery_id }
    }
}

impl Drop for Sending<'_> {
    fn drop(&mut self) {
        lock(&self.worker.state).sending.remove(self.delivery_id);
    }
}

/// The request of a row, or the reason it cannot be sent.
fn request_of(
    facade: &EntityFacade,
    row: &EntityValue,
    mapping: &EntityValue,
    event: &EntityValue,
    bridge_id: &str,
) -> Result<Result<DeliveryRequest, (String, String)>, LibError> {
    let room_id = text_of(row, "chatRoomId").unwrap_or_default();
    let content: serde_json::Value = text_of(event, "contentJson")
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(serde_json::Value::Null);
    let kind = match text_of(event, "eventTypeEnumId").as_deref() {
        Some("CetMessage") => DeliveryKind::Message,
        Some("CetEdit") => DeliveryKind::Edit,
        Some("CetReaction") => DeliveryKind::Reaction,
        Some("CetRedaction") => DeliveryKind::Redaction,
        other => {
            return Ok(Err((
                "unsupported".to_string(),
                format!("A {} event is not sent to a bridge", other.unwrap_or("blank")),
            )));
        }
    };
    if kind == DeliveryKind::Message && text_of(event, "redactedDate").is_some() {
        return Ok(Err((
            "redacted".to_string(),
            "The message was deleted before it was sent".to_string(),
        )));
    }
    let target_seq = match kind {
        DeliveryKind::Message => None,
        DeliveryKind::Edit => int_of(event, "editsEventSeq"),
        DeliveryKind::Reaction | DeliveryKind::Redaction => int_of(event, "relatesToEventSeq"),
    };
    // a reaction delete names the reaction; its key is in the redaction's content
    let reaction_key = match kind {
        DeliveryKind::Reaction => content.get("key").and_then(|key| key.as_str()).map(str::to_string),
        DeliveryKind::Redaction if content.get("target").and_then(|target| target.as_str()) == Some("reaction") => {
            content.get("key").and_then(|key| key.as_str()).map(str::to_string)
        }
        _ => None,
    };
    let mut target_remote_id = None;
    if let Some(target) = target_seq {
        target_remote_id = remote_id_of(facade, row, &room_id, target, bridge_id)?;
        if target_remote_id.is_none() {
            return Ok(Err((
                "targetNotDelivered".to_string(),
                "What it is about never reached this network".to_string(),
            )));
        }
    }
    // a reply's target on this network, when it has one there: never a refusal, the reply goes as a plain message
    let reply_to_remote_id = match (kind, int_of(event, "replyToEventSeq")) {
        (DeliveryKind::Message, Some(target)) => sent_or_external_id(facade, &room_id, target, bridge_id)?,
        _ => None,
    };
    let html = match kind {
        DeliveryKind::Message | DeliveryKind::Edit => content
            .get("body")
            .and_then(|body| body.as_str())
            .map(str::to_string)
            .or_else(|| {
                content
                    .get("poll")
                    .and_then(|poll| poll.get("question"))
                    .and_then(|question| question.as_str())
                    .map(str::to_string)
            }),
        _ => None,
    };
    let rich = match kind {
        DeliveryKind::Message => content.get("rich").filter(|rich| rich.is_object()).cloned(),
        _ => None,
    };
    // a location with both coordinates, for an adapter that sends a place (phase 20)
    let location = match kind {
        DeliveryKind::Message => content
            .get("location")
            .filter(|place| place.get("latitude").and_then(serde_json::Value::as_f64).is_some())
            .filter(|place| place.get("longitude").and_then(serde_json::Value::as_f64).is_some())
            .cloned(),
        _ => None,
    };
    let sender_name = sender_name(facade, event)?;
    let origin = relay::origin_of(facade, event, bridge_id)?;
    let attachments = match kind {
        DeliveryKind::Message => attachments_of(facade, &room_id, int_of(row, "eventSeq").unwrap_or(0))?,
        _ => Vec::new(),
    };
    // a sticker goes as its picture alone; its words ("Sticker 👍") only where there is no picture to send (phase 20)
    let sticker_picture = kind == DeliveryKind::Message
        && content.get("sticker").is_some_and(|sticker| sticker.is_object())
        && !attachments.is_empty();
    let (text, html) = if sticker_picture {
        (None, None)
    } else {
        (text_of(event, "bodyText"), html)
    };
    // the words sent alone if its files are refused
    let text_form = if attachments.is_empty() {
        None
    } else {
        text_of(event, "bodyText")
    };
    // a poll's question and its options' count, for a network that sends a stub of it (CM16); a message whose poll
    // is gone (no ChatPoll row) goes as its text
    let poll = match kind {
        DeliveryKind::Message => match content
            .get("poll")
            .and_then(|poll| poll.get("question"))
            .and_then(|question| question.as_str())
        {
            Some(question) => {
                poll_options(facade, &room_id, int_of(row, "eventSeq").unwrap_or(0))?.map(|options| PollSummary {
                    question: question.to_string(),
                    options,
                })
            }
            None => None,
        },
        _ => None,
    };
    // RCS only: the message's own choice, else its room's (plans/archive/Comms-Messaging2.md §1)
    let rcs_only = match kind {
        DeliveryKind::Message => match content.get("rcsOnly").and_then(serde_json::Value::as_bool) {
            Some(only) => Some(only),
            None => room_rcs_only(facade, &room_id)?,
        },
        _ => None,
    };
    Ok(Ok(DeliveryRequest {
        chat_bridge_delivery_id: text_of(row, "chatBridgeDeliveryId").unwrap_or_default(),
        idempotency_key: text_of(row, "idempotencyKey").unwrap_or_default(),
        chat_room_id: room_id,
        event_seq: int_of(row, "eventSeq").unwrap_or(0),
        external_room_id: text_of(mapping, "externalRoomId").unwrap_or_default(),
        external_thread_id: text_of(mapping, "externalThreadId"),
        kind,
        text,
        html,
        sender_name,
        sender_user_id: text_of(event, "senderUserId"),
        origin_network: origin.network,
        relay_mark: origin.mark,
        attachments,
        target_remote_id,
        reply_to_remote_id,
        reaction_key,
        rich,
        location,
        text_form,
        poll,
        rcs_only,
        attempt: 0,
    }))
}

/// A room's RCS only (`ChatRoom.rcsOnly`): Y true, N false, else none.
fn room_rcs_only(facade: &EntityFacade, room_id: &str) -> Result<Option<bool>, LibError> {
    let room = facade
        .find("moqui.chat.ChatRoom")?
        .eq("chatRoomId", Value::string(room_id))
        .select_field("rcsOnly")
        .disable_authz()
        .one()?;
    Ok(match room.and_then(|row| text_of(&row, "rcsOnly")).as_deref() {
        Some("Y") => Some(true),
        Some("N") => Some(false),
        _ => None,
    })
}

/// How many options the poll of a message has; none when the message has no poll row.
fn poll_options(facade: &EntityFacade, room_id: &str, seq: i64) -> Result<Option<usize>, LibError> {
    let poll = facade
        .find("moqui.chat.ChatPoll")?
        .eq("chatRoomId", Value::string(room_id))
        .eq("eventSeq", Value::I64(seq))
        .disable_authz()
        .one()?;
    if poll.is_none() {
        return Ok(None);
    }
    let count = facade
        .find("moqui.chat.ChatPollOption")?
        .eq("chatRoomId", Value::string(room_id))
        .eq("eventSeq", Value::I64(seq))
        .disable_authz()
        .count()?;
    Ok(Some(usize::try_from(count).unwrap_or(0)))
}

/// The files of a message, in their order.
fn attachments_of(facade: &EntityFacade, room_id: &str, seq: i64) -> Result<Vec<DeliveryAttachment>, LibError> {
    Ok(facade
        .find("moqui.chat.ChatAttachment")?
        .eq("chatRoomId", Value::string(room_id))
        .eq("eventSeq", Value::I64(seq))
        .order_by("attachmentSeq", false)
        .disable_authz()
        .list()?
        .values()
        .iter()
        .map(|row| DeliveryAttachment {
            chat_attachment_id: text_of(row, "chatAttachmentId").unwrap_or_default(),
            file_name: text_of(row, "fileName"),
            content_type: text_of(row, "contentType"),
            file_size: int_of(row, "fileSize"),
        })
        .collect())
}

/// The network's id of event `target`: the remote id of its delivery to this mapping (the row's dependency), else its
/// external mapping on this bridge (an event that came from it).
fn remote_id_of(
    facade: &EntityFacade,
    row: &EntityValue,
    room_id: &str,
    target: i64,
    bridge_id: &str,
) -> Result<Option<String>, LibError> {
    if let Some(depends) = text_of(row, "dependsOnDeliveryId") {
        if let Some(dependency) = facade
            .find(DELIVERY)?
            .eq("chatBridgeDeliveryId", Value::string(&depends))
            .disable_authz()
            .one()?
        {
            if text_of(&dependency, "statusId").as_deref() == Some(ACCEPTED) {
                return Ok(text_of(&dependency, "remoteEventId"));
            }
        }
    }
    Ok(facade
        .find(EXTERNAL_EVENT)?
        .eq("chatRoomId", Value::string(room_id))
        .eq("eventSeq", Value::I64(target))
        .eq("chatBridgeId", Value::string(bridge_id))
        .order_by("createdDate", false)
        .limit(1)
        .disable_authz()
        .list()?
        .values()
        .first()
        .and_then(|row| text_of(row, "externalEventId")))
}

/// The network's id of event `target` of room `room_id` on bridge `bridge_id`, for a reply: its accepted delivery's
/// remote id (the first part of a message the network took in several), else its external mapping on the bridge (an
/// event that came from it). None when it never reached the network.
fn sent_or_external_id(
    facade: &EntityFacade,
    room_id: &str,
    target: i64,
    bridge_id: &str,
) -> Result<Option<String>, LibError> {
    let sent = facade
        .find(DELIVERY)?
        .eq("chatRoomId", Value::string(room_id))
        .eq("eventSeq", Value::I64(target))
        .eq("chatBridgeId", Value::string(bridge_id))
        .eq("statusId", Value::string(ACCEPTED))
        .disable_authz()
        .list()?
        .values()
        .iter()
        .find_map(|row| text_of(row, "remoteEventId"));
    if sent.is_some() {
        return Ok(sent);
    }
    Ok(facade
        .find(EXTERNAL_EVENT)?
        .eq("chatRoomId", Value::string(room_id))
        .eq("eventSeq", Value::I64(target))
        .eq("chatBridgeId", Value::string(bridge_id))
        .order_by("createdDate", false)
        .limit(1)
        .disable_authz()
        .list()?
        .values()
        .first()
        .and_then(|row| text_of(row, "externalEventId")))
}

/// The name of an event's sender for a text to a user of the room: that of a contact of a conversation with another XMPP
/// server as this user, whom the text goes to, named them, else [`sender_name`].
pub(super) fn sender_name_for_user(facade: &EntityFacade, event: &EntityValue) -> Result<Option<String>, LibError> {
    if text_of(event, "senderUserId").is_none() {
        if let Some((room, actor)) = text_of(event, "chatRoomId").zip(text_of(event, "senderActorId")) {
            if let Some(name) = super::chat::contact_name(facade, &room, &actor) {
                return Ok(Some(name));
            }
        }
    }
    sender_name(facade, event)
}

/// The name of an event's sender, as a delivery to another network says it: the local user's, or the external actor's.
/// Never the name a user gave a contact, which is that user's own.
pub(super) fn sender_name(facade: &EntityFacade, event: &EntityValue) -> Result<Option<String>, LibError> {
    if let Some(user) = text_of(event, "senderUserId") {
        let account = facade
            .find("moqui.security.UserAccount")?
            .eq("userId", Value::string(&user))
            .disable_authz()
            .one()?;
        return Ok(account
            .and_then(|row| text_of(&row, "userFullName").or_else(|| text_of(&row, "username")))
            .or(Some(user)));
    }
    let Some(actor) = text_of(event, "senderActorId") else {
        return Ok(None);
    };
    // a room's text member (plans/archive/Comms-Messaging.md §18.3 phase 18): the name the room gave them, the room's alone
    if let Some(room) = text_of(event, "chatRoomId") {
        let member = facade
            .find(MAPPING)?
            .eq("chatRoomId", Value::string(&room))
            .eq("memberChatActorId", Value::string(&actor))
            .condition(Condition::is_null("thruDate"))
            .disable_authz()
            .one()?;
        if let Some(name) = member.and_then(|row| text_of(&row, "memberName")) {
            return Ok(Some(name));
        }
    }
    let external = facade
        .find(ACTOR)?
        .eq("chatActorId", Value::string(&actor))
        .disable_authz()
        .one()?
        .and_then(|row| text_of(&row, "chatExternalUserId"));
    let Some(external) = external else {
        return Ok(None);
    };
    Ok(facade
        .find("moqui.chat.ChatExternalUser")?
        .eq("chatExternalUserId", Value::string(&external))
        .disable_authz()
        .one()?
        .and_then(|row| text_of(&row, "displayName").or_else(|| text_of(&row, "externalUserId"))))
}

/// End a row's attempt: its status, reason and error, the remote id, and no lease. Only while the row is still pending
/// on `attempt` (the attempt this worker claimed, or the count it read before a claim), so a worker whose lease ran out
/// while it sent does not overwrite the outcome of the worker that took the row over; an acceptance is kept over any
/// state but accepted, as the network has the message whoever else tried.
#[allow(clippy::too_many_arguments)]
fn finish(
    facade: &EntityFacade,
    delivery_id: &str,
    attempt: i64,
    status: &str,
    reason: Option<&str>,
    error: Option<&str>,
    remote_id: Option<&str>,
    now: i64,
) -> Result<(), LibError> {
    let text = |value: Option<&str>| value.map_or(Value::Null, Value::string);
    let mut fields = vec![
        ("statusId".to_string(), Value::string(status)),
        ("reasonCode".to_string(), text(reason)),
        ("leaseOwner".to_string(), Value::Null),
        ("leaseExpireDate".to_string(), Value::Null),
        ("nextAttemptDate".to_string(), Value::Null),
    ];
    if error.is_some() {
        fields.push(("lastError".to_string(), text(error)));
    }
    if status == ACCEPTED {
        fields.push(("remoteEventId".to_string(), text(remote_id)));
        fields.push(("acceptedDate".to_string(), stamp(now)));
        fields.push(("lastError".to_string(), Value::Null));
    }
    force_new(facade, DELIVERY, || {
        let find = facade
            .find(DELIVERY)?
            .eq("chatBridgeDeliveryId", Value::string(delivery_id));
        let find = if status == ACCEPTED {
            find.condition(Condition::not_equals("statusId", Value::string(ACCEPTED)))
        } else {
            find.eq("statusId", Value::string(PENDING))
                .eq("attemptCount", Value::I64(attempt))
        };
        find.disable_authz().update_all(fields)
    })?;
    Ok(())
}

/// Keep the network's id of an event this node sent (origin outbound), so the network's echo of it is suppressed and
/// later edits find it. One already kept (an echo that came first) stays.
fn record_external(
    facade: &EntityFacade,
    room_id: &str,
    seq: i64,
    bridge_id: &str,
    mapping: &EntityValue,
    remote_id: &str,
    now: i64,
) {
    let external_room = text_of(mapping, "externalRoomId").unwrap_or_default();
    let result = force_new(facade, EXTERNAL_EVENT, || {
        let known = facade
            .find(EXTERNAL_EVENT)?
            .eq("chatBridgeId", Value::string(bridge_id))
            .eq("externalRoomId", Value::string(&external_room))
            .eq("externalEventId", Value::string(remote_id))
            .disable_authz()
            .count()?;
        if known > 0 {
            return Ok(());
        }
        let mut row = facade.make_value(EXTERNAL_EVENT)?;
        row.set_sequenced_id_primary(facade)?;
        row.set("chatRoomId", Value::string(room_id));
        row.set("eventSeq", Value::I64(seq));
        row.set("chatBridgeId", Value::string(bridge_id));
        row.set(
            "chatRoomBridgeId",
            text_of(mapping, "chatRoomBridgeId").map_or(Value::Null, Value::string),
        );
        row.set("externalRoomId", Value::string(&external_room));
        row.set("externalEventId", Value::string(remote_id));
        row.set("originEnumId", Value::string("CeoOutbound"));
        row.set("originDate", stamp(now));
        row.set("createdDate", stamp(now));
        row.create(facade)
    });
    if let Err(error) = result {
        tracing::warn!("Could not keep the network id {remote_id} of chat event {room_id}::{seq}: {error}");
    }
}

/// Push a message's delivery state to its room (`ChatBridgeServices.push#DeliveryState`); a failure is logged.
fn push_state(room_id: &str, seq: i64) {
    let parameters = BTreeMap::from([
        ("chatRoomId".to_string(), Value::string(room_id)),
        ("eventSeq".to_string(), Value::I64(seq)),
    ]);
    if let Err(error) = super::shell::call_tolerant("org.moqui.chat.ChatBridgeServices.push#DeliveryState", &parameters)
    {
        tracing::warn!("Could not push the delivery state of chat event {room_id}::{seq}: {error}");
    }
}

#[path = "chat_bridge_web.rs"]
mod web;
pub use web::{
    bridge_media_left, count_media_day, delivery_file, media, media_answer, media_at, media_token_valid, media_url,
    replay_finish, replay_take, replay_window_ms, webhook, webhook_public_url, webhook_refused, FetchedMedia,
    MediaAnswer, MediaFile, Replay, WebhookRequest, WebhookResponse, QUERY_DIGEST_HEADER, WEBHOOK_MARK,
};

#[path = "chat_bridge_edge.rs"]
mod edge;
pub use edge::{
    fill_webhook_keys, media_urls, refused_webhooks, sweep_edge_media, MediaUrls, KIND_MEDIA, KIND_WEBHOOK,
    MEDIA_RETRY_MILLIS, REFUSED, REPLICA_SET,
};

#[path = "chat_bridge_provider.rs"]
mod provider;
pub use provider::{CONTENT_SWEEP_AGE_MILLIS, RCS_READ_PREFERENCE, TYPING_EVERY_MILLIS};

#[path = "chat_bridge_files.rs"]
mod files;

#[path = "chat_bridge_jobs.rs"]
mod jobs;

#[path = "chat_bridge_relay.rs"]
mod relay;
pub use relay::{room_tag, server_mark, strip_mark, RelayMark, MARK_SIGN, MAX_HOPS};

#[cfg(test)]
#[path = "chat_bridge_tests.rs"]
mod tests;
