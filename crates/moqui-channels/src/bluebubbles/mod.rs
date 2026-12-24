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

//! The iMessage adapter, `bluebubbles` (plans/archive/Comms-Messaging2.md §5, docs/interfaces/iMessage.md): one person's
//! iMessage, through BlueBubbles Server on a Mac that stays on and signed in to their Apple ID, as a bridge of type
//! `CbtIMessage`. Built under the `imessage` feature. Not yet tested with a Mac: it is built against a fake BlueBubbles
//! (`bluebubbles/tests.rs`).
//!
//! - **The rooms.** Each iMessage chat on the Mac is a private room the bridge's owner owns, made by
//!   `IMessageServices.ensure#Room`: `dm:<address>` for a direct chat, `g:<chat identifier>` for a group, the full chat
//!   guid last seen its mapping's `externalThreadId` (a send uses it). Texts the Mac passes on from the paired iPhone
//!   (`SMS;` and `RCS;` chats) are left: they stay on the user's SMS bridge.
//! - **In** ([`events`], [`sync`]): the bridge's own webhook on the Mac ([`ChatBridgeAdapter::webhook`], the secret in
//!   its URL's query: [`WebhookVerification::CoreQuery`]) names a message; the webhook is answered at once and the bridge's
//!   own thread ([`named`]) fetches the message by its guid on the adapter's connection and ingests what the Mac
//!   answers, never the webhook's body. A catch-up every `syncMinutes` through
//!   `message/query` from the bridge's mark (`ChatBridge.syncCursor`) takes what a webhook lost, and an hourly recheck of
//!   the last day's messages the edits, unsends and receipts a lost webhook carried. One node of a cluster holds each
//!   bridge's lease ([`sync::Coordinator`]): only it registers the webhook, reads the Mac's health and catches up.
//! - **Out** ([`ChatBridgeAdapter::deliver`]): only the owner's events (`notBridgeOwner`). A message's text, then each of
//!   its files; a reply, a tapback, an edit and an unsend through BlueBubbles' Private API when the Mac reports it.
//! - **The password** goes in every call's query (BlueBubbles has no header): so https only, but to a private address
//!   an administrator allows (`lanHttp`); a call follows no redirect, and a URL with it is never logged.
//!
//! The settings, from the bridge's `configJson` ([`Config`]): `serverUrl`, `password` and `ownerUserId` (all required),
//! `webhookSecret` (made by `check#Bridge`), `webhookUrl`, `syncMinutes` (5), `backfillDays` (30), `maxRooms` (200, read
//! by `ensure#Room`), `sendsPerMinute` (20), `maxInboundMediaBytes` (50 MiB), `readReceipts` (false), `lanHttp` (false),
//! and for a test's fake `allowInternalAddresses` (never on production) and `sync` (false: no coordinator; a test drives
//! [`sync::Session`]).

pub mod api;
pub mod events;
mod named;
pub mod sync;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;
use moqui_core::extension::RustServiceFn;
use moqui_core::service::chat_bridge::{
    delivery_file, replay_finish, replay_take, BridgeInfo, Capabilities, ChatBridgeAdapter, DeliveryKind,
    DeliveryOutcome, DeliveryRequest, Encryption, FetchedMedia, Replay, WebhookEventKey, WebhookRequest,
    WebhookResponse, WebhookVerification,
};
use moqui_lib::error::Error as LibError;
use moqui_lib::http::RestClient;
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use crate::sms::{flag_of, number_of, text_of};
use api::{Api, ApiError, ServerInfo};

/// The adapter's name, a `ChatBridge`'s `adapterName`.
pub const ADAPTER: &str = "bluebubbles";
/// The bridge type of an iMessage bridge.
pub const BRIDGE_TYPE: &str = "CbtIMessage";
/// The most a file to or from the Mac may be, whatever a bridge says.
pub const MEDIA_CAP: u64 = 100 * 1024 * 1024;
/// A file fetched from the Mac, unless the bridge says less.
pub const INBOUND_MEDIA: u64 = 50 * 1024 * 1024;
/// The oldest BlueBubbles Server the adapter talks to: it maps macOS 26's chat guids, checks the password in constant
/// time, and has webhooks over REST.
pub const MIN_SERVER: (u32, u32, u32) = (1, 9, 10);
/// The bridge's last error below [`MIN_SERVER`].
pub const OLD_SERVER: &str = "oldServer: BlueBubbles Server 1.9.10 or later is needed";
/// The bridge's last error when the Mac refuses the password.
pub const REFUSED: &str = "passwordRefused: BlueBubbles refused the password: set the server's password again";
/// The prefix of every `tempGuid` this server sends.
pub const TEMP_GUID: &str = "mq-";
/// iMessage's six tapbacks and the reactions they are here, in BlueBubbles' order.
pub const TAPBACKS: [(&str, &str); 6] = [
    ("love", "❤️"),
    ("like", "👍"),
    ("dislike", "👎"),
    ("laugh", "😂"),
    ("emphasize", "‼️"),
    ("question", "❓"),
];
/// How long a node's copy of a Mac's `/server/info` serves capabilities before it is read again (in the background).
const INFO_KEPT: Duration = Duration::from_secs(600);
/// A typing indicator is taken down this long after the last one.
const TYPING_STOP: Duration = Duration::from_secs(10);
/// The most an answer of the Mac may be, but for a page of its messages ([`api::Api::query`]) and a file's bytes.
const ANSWER_CAP: u64 = 1024 * 1024;

// ---- the settings ----

/// An iMessage bridge's settings (see the module notes). Its `Debug` never shows the password.
#[derive(Clone)]
pub struct Config {
    /// No trailing `/`.
    pub server_url: Option<String>,
    pub password: Option<String>,
    pub owner: Option<String>,
    pub webhook_secret: Option<String>,
    pub webhook_url: Option<String>,
    pub sync_minutes: u64,
    pub backfill_days: i64,
    pub sends_per_minute: u32,
    pub max_inbound_media_bytes: u64,
    pub read_receipts: bool,
    /// An administrator's: the Mac is on the server's network, at a private address, over http.
    pub lan_http: bool,
    /// A test's fake: any address, http too.
    pub allow_internal: bool,
    /// Whether the node's coordinator holds the bridge (false: a test drives [`sync::Session`]).
    pub sync: bool,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("server_url", &self.server_url)
            .field("password", &self.password.as_ref().map(|_| "[redacted]"))
            .field("owner", &self.owner)
            .field("webhook_secret", &self.webhook_secret.as_ref().map(|_| "[redacted]"))
            .field("webhook_url", &self.webhook_url)
            .field("sync_minutes", &self.sync_minutes)
            .field("backfill_days", &self.backfill_days)
            .field("lan_http", &self.lan_http)
            .field("allow_internal", &self.allow_internal)
            .finish_non_exhaustive()
    }
}

/// Why a Mac's address is refused for a password sent in clear text, else none: https, or http only to a private or
/// loopback address written out with `lan_http` (an administrator's), or to a test's fake.
pub fn address_refusal(url: &str, lan_http: bool, allow_internal: bool) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    if moqui_lib::http::host_and_port(url).is_none() || !(lower.starts_with("https://") || lower.starts_with("http://"))
    {
        return Some(format!(
            "badUrl: {} is not an http or https address",
            moqui_lib::http::redacted(url)
        ));
    }
    if lower.starts_with("https://") || allow_internal {
        return None;
    }
    let private = moqui_lib::http::host_address(url)
        .is_some_and(|ip| moqui_lib::net::internal_address(ip) && !moqui_lib::net::link_local_address(ip));
    if lan_http && private {
        // the LAN client uses no proxy (`no_proxy`): none sees the password in a plain-http URL
        return None;
    }
    Some(if lan_http {
        "notHttps: http goes only to the Mac's private address on this server's network: use https for any other"
            .to_string()
    } else {
        "notHttps: The Mac's address is not https: the password would go in clear text".to_string()
    })
}

impl Config {
    pub fn of(config: &Json) -> Self {
        let allow_internal = !moqui_core::web::is_production() && flag_of(config, "allowInternalAddresses");
        Self {
            server_url: text_of(config, "serverUrl").map(|url| url.trim_end_matches('/').to_string()),
            password: text_of(config, "password"),
            owner: text_of(config, "ownerUserId"),
            webhook_secret: text_of(config, "webhookSecret"),
            webhook_url: text_of(config, "webhookUrl"),
            sync_minutes: number_of(config, "syncMinutes")
                .and_then(|n| u64::try_from(n).ok())
                .filter(|n| *n > 0)
                .unwrap_or(5)
                .min(24 * 60),
            backfill_days: number_of(config, "backfillDays")
                .filter(|n| *n >= 0)
                .unwrap_or(30)
                .min(3650),
            sends_per_minute: number_of(config, "sendsPerMinute")
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(20),
            max_inbound_media_bytes: number_of(config, "maxInboundMediaBytes")
                .and_then(|n| u64::try_from(n).ok())
                .filter(|n| *n > 0)
                .unwrap_or(INBOUND_MEDIA)
                .min(MEDIA_CAP),
            read_receipts: flag_of(config, "readReceipts"),
            lan_http: flag_of(config, "lanHttp"),
            allow_internal,
            sync: !config
                .get("sync")
                .is_some_and(|value| value.as_bool() == Some(false) || value.as_str() == Some("false")),
        }
    }

    /// What is missing or unsafe for the bridge to connect, as `code: text` (the bridge's last error).
    ///
    /// # Errors
    ///
    /// The first problem.
    pub fn check(&self) -> Result<(), String> {
        let Some(url) = self.server_url.as_deref() else {
            return Err("noServer: The iMessage bridge has no serverUrl (its BlueBubbles Server)".to_string());
        };
        if self.password.is_none() {
            return Err("noPassword: The iMessage bridge has no password (its BlueBubbles Server's)".to_string());
        }
        if self.owner.is_none() {
            return Err("noOwner: The iMessage bridge has no ownerUserId".to_string());
        }
        match address_refusal(url, self.lan_http, self.allow_internal) {
            Some(refused) => Err(refused),
            None => Ok(()),
        }
    }

    /// `text` with the password and the webhook's secret taken out: what an error kept or logged may say.
    pub fn scrub(&self, text: &str) -> String {
        let mut out = text.to_string();
        for secret in [self.password.as_deref(), self.webhook_secret.as_deref()]
            .into_iter()
            .flatten()
        {
            if !secret.is_empty() {
                out = out.replace(secret, "[secret]");
                let encoded = api::encode(secret);
                if encoded != secret {
                    out = out.replace(&encoded, "[secret]");
                }
            }
        }
        out
    }

    /// The address of attachment `guid` on the Mac, without the password (what `process#InboundItem` keeps).
    pub fn attachment_url(&self, guid: &str) -> Option<String> {
        let base = self.server_url.as_deref()?;
        Some(format!("{base}/api/v1/attachment/{guid}/download"))
    }

    /// The attachment guid of a file address the adapter made ([`Config::attachment_url`]), else none: only those are
    /// fetched, with the password.
    pub fn attachment_of(&self, url: &str) -> Option<String> {
        let base = self.server_url.as_deref()?;
        let rest = url.strip_prefix(&format!("{base}/api/v1/attachment/"))?;
        let guid = rest.strip_suffix("/download")?;
        api::valid_guid(guid).then(|| guid.to_string())
    }

    /// What the Mac's connection and the webhook depend on: a change reads the Mac again and registers the webhook again.
    pub fn fingerprint(&self) -> String {
        let text = format!(
            "{}|{}|{}|{}|{}|{}",
            self.server_url.as_deref().unwrap_or_default(),
            self.password.as_deref().unwrap_or_default(),
            self.owner.as_deref().unwrap_or_default(),
            self.webhook_secret.as_deref().unwrap_or_default(),
            self.webhook_url.as_deref().unwrap_or_default(),
            self.lan_http
        );
        let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, text.as_bytes());
        digest
            .as_ref()
            .iter()
            .take(12)
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

// ---- a room's id ----

/// What a mapping's `externalRoomId` names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Room {
    /// A direct chat with this address (an E.164 number, or an email in lower case).
    Direct(String),
    /// A group chat, by its chat identifier (`chat123456789`).
    Group(String),
}

/// Whether `text` may be a room's part: an address or a chat identifier.
fn valid_part(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 200
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'+' | b'.' | b'@' | b'-'))
}

impl Room {
    pub fn parse(external_room_id: &str) -> Option<Self> {
        if let Some(address) = external_room_id.strip_prefix("dm:") {
            return valid_part(address).then(|| Room::Direct(address.to_string()));
        }
        if let Some(id) = external_room_id.strip_prefix("g:") {
            return valid_part(id).then(|| Room::Group(id.to_string()));
        }
        None
    }

    pub fn external_id(&self) -> String {
        match self {
            Room::Direct(address) => format!("dm:{address}"),
            Room::Group(id) => format!("g:{id}"),
        }
    }

    /// The chat guid of a direct room with no chat on the Mac yet: the apple-script path sends to it all the same.
    pub fn default_guid(&self) -> Option<String> {
        match self {
            Room::Direct(address) => Some(format!("iMessage;-;{address}")),
            Room::Group(_) => None,
        }
    }
}

/// An address as a person's id: an email in lower case, a number as it is.
pub fn address_id(address: &str) -> String {
    let address = address.trim();
    if address.contains('@') {
        address.to_lowercase()
    } else {
        address.to_string()
    }
}

/// The room of a chat guid (`iMessage;-;+15551234567`, `iMessage;+;chat123`, `any;-;...` on macOS 26), when it is an
/// iMessage chat: an `SMS;` or `RCS;` chat (a text through the paired iPhone) is none.
pub fn room_of_guid(guid: &str) -> Option<Room> {
    let mut parts = guid.splitn(3, ';');
    let (service, kind, id) = (parts.next()?, parts.next()?, parts.next()?);
    if !(service.eq_ignore_ascii_case("iMessage") || service.eq_ignore_ascii_case("any")) {
        return None;
    }
    match kind {
        "-" => {
            let address = address_id(id);
            valid_part(&address).then_some(Room::Direct(address))
        }
        "+" => valid_part(id).then(|| Room::Group(id.to_string())),
        _ => None,
    }
}

/// The tapback of a reaction key (variation selectors and skin tones ignored), else none: iMessage carries only six.
pub fn tapback_of(key: &str) -> Option<&'static str> {
    let bare: String = key
        .chars()
        .filter(|c| !matches!(*c, '\u{FE0E}' | '\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}'))
        .collect();
    TAPBACKS.iter().find_map(|(name, emoji)| {
        let plain: String = emoji.chars().filter(|c| *c != '\u{FE0F}').collect();
        (plain == bare).then_some(*name)
    })
}

/// The reaction key of a tapback's name.
pub fn key_of_tapback(name: &str) -> Option<&'static str> {
    TAPBACKS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, emoji)| *emoji)
}

// ---- the adapter ----

/// A node's copy of a Mac's `/server/info`.
#[derive(Clone, Debug)]
struct Kept {
    at: Instant,
    fingerprint: String,
    info: ServerInfo,
}

/// A typing indicator to take down: when it was last shown, and the bridge's settings to call with.
struct Typing {
    at: Instant,
    config: Config,
}

/// What the adapter keeps between calls, shared with its node's coordinator.
#[derive(Default)]
pub struct Inner {
    /// A public Mac's client (every internal address refused), a LAN Mac's (link-local and metadata refused) and a test
    /// fake's (none refused): none follows a redirect, as the password is in the URL.
    public: OnceLock<RestClient>,
    lan: OnceLock<RestClient>,
    internal: OnceLock<RestClient>,
    /// Each bridge's Mac, as this node last read it.
    info: Mutex<HashMap<String, Kept>>,
    /// The bridges whose Mac is being read again in the background.
    refreshing: Mutex<HashSet<String>>,
    /// The typing indicators shown, by bridge and chat guid, and whether the thread that takes them down runs.
    typing: Mutex<HashMap<(String, String), Typing>>,
    typing_runs: AtomicBool,
    /// The messages the bridges' webhooks named, being read from their Macs.
    named: Mutex<named::Reading>,
    /// This node's coordinator, once a bridge started.
    coordinator: Mutex<Option<Arc<sync::Coordinator>>>,
    /// The coordinator's timing (a test's own, else the defaults).
    timing: Mutex<Option<sync::Timing>>,
}

fn client(cell: &OnceLock<RestClient>, guard: impl FnOnce(RestClient) -> RestClient) -> &RestClient {
    cell.get_or_init(|| {
        guard(
            RestClient::new()
                // a send waits for the Mac's database, up to 60 s
                .timeout(Duration::from_secs(90))
                .connect_timeout(Duration::from_secs(10))
                // a file's; each other call has its own bound
                .max_response_bytes(MEDIA_CAP)
                .redirects(0, false),
        )
    })
}

impl Inner {
    /// The client for a bridge's settings: see [`Inner::public`].
    pub fn client(&self, config: &Config) -> &RestClient {
        if config.allow_internal {
            client(&self.internal, |c| c)
        } else if config.lan_http {
            client(&self.lan, |c| c.deny_link_local_addresses(true).no_proxy(true))
        } else {
            client(&self.public, |c| c.deny_internal_addresses(true))
        }
    }

    pub fn api<'a>(&'a self, config: &'a Config) -> Api<'a> {
        Api::new(self.client(config), config)
    }

    /// The coordinator's timing.
    pub fn timing(&self) -> sync::Timing {
        lock(&self.timing).clone().unwrap_or_default()
    }

    /// Bridge `bridge_id`'s Mac as this node knows it, when it read it for these settings.
    pub fn known_info(&self, bridge_id: &str, config: &Config) -> Option<ServerInfo> {
        let fingerprint = config.fingerprint();
        lock(&self.info)
            .get(bridge_id)
            .filter(|kept| kept.fingerprint == fingerprint)
            .map(|kept| kept.info.clone())
    }

    /// Keep what the Mac answered.
    pub fn keep_info(&self, bridge_id: &str, config: &Config, info: &ServerInfo) {
        lock(&self.info).insert(
            bridge_id.to_string(),
            Kept {
                at: Instant::now(),
                fingerprint: config.fingerprint(),
                info: info.clone(),
            },
        );
    }

    /// The Mac refused a Private API call: its tapbacks, edits and unsend are off until it is read again.
    fn private_api_off(&self, bridge_id: &str) {
        if let Some(kept) = lock(&self.info).get_mut(bridge_id) {
            kept.info.private_api = false;
        }
    }

    /// Read bridge `bridge_id`'s Mac now and keep it.
    ///
    /// # Errors
    ///
    /// The Mac's refusal or the request's failure.
    pub fn read_info(&self, bridge_id: &str, config: &Config) -> Result<ServerInfo, ApiError> {
        let info = self.api(config).info()?;
        self.keep_info(bridge_id, config, &info);
        Ok(info)
    }

    /// The Mac as this node knows it, read now when it has no copy (a send may wait for it).
    fn info_now(&self, bridge_id: &str, config: &Config) -> Option<ServerInfo> {
        self.known_info(bridge_id, config)
            .or_else(|| self.read_info(bridge_id, config).ok())
    }

    /// The Mac as this node knows it, for the capabilities: a copy over [`INFO_KEPT`] old is read again in the
    /// background, never here.
    fn info_for_capabilities(self: &Arc<Self>, bridge: &BridgeInfo, config: &Config) -> Option<ServerInfo> {
        let fingerprint = config.fingerprint();
        let kept = lock(&self.info).get(&bridge.chat_bridge_id).cloned();
        let stale = kept
            .as_ref()
            .is_none_or(|kept| kept.fingerprint != fingerprint || kept.at.elapsed() >= INFO_KEPT);
        if stale && config.check().is_ok() && lock(&self.refreshing).insert(bridge.chat_bridge_id.clone()) {
            let inner = Arc::clone(self);
            let (id, config) = (bridge.chat_bridge_id.clone(), config.clone());
            let spawned = std::thread::Builder::new()
                .name("moqui-imessage-info".to_string())
                .spawn(move || {
                    if let Err(error) = inner.read_info(&id, &config) {
                        tracing::debug!(
                            "iMessage bridge {id}: its Mac was not read: {}",
                            config.scrub(&error.text())
                        );
                    }
                    lock(&inner.refreshing).remove(&id);
                });
            if spawned.is_err() {
                lock(&self.refreshing).remove(&bridge.chat_bridge_id);
            }
        }
        kept.filter(|kept| kept.fingerprint == fingerprint)
            .map(|kept| kept.info)
    }

    /// Show a typing indicator in chat `chat_guid`, and take it down [`TYPING_STOP`] after the last.
    fn typing(self: &Arc<Self>, bridge_id: &str, config: &Config, chat_guid: &str) -> Result<(), ApiError> {
        self.api(config)
            .post(&format!("/chat/{}/typing", api::encode(chat_guid)), &json!({}))?;
        lock(&self.typing).insert(
            (bridge_id.to_string(), chat_guid.to_string()),
            Typing {
                at: Instant::now(),
                config: config.clone(),
            },
        );
        if !self.typing_runs.swap(true, Ordering::SeqCst) {
            let inner = Arc::downgrade(self);
            let spawned = std::thread::Builder::new()
                .name("moqui-imessage-typing".to_string())
                .spawn(move || typing_stops(&inner));
            if spawned.is_err() {
                self.typing_runs.store(false, Ordering::SeqCst);
            }
        }
        Ok(())
    }
}

/// The thread that takes typing indicators down: each [`TYPING_STOP`] after its last, then it ends once none is shown.
fn typing_stops(inner: &std::sync::Weak<Inner>) {
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let Some(inner) = inner.upgrade() else { return };
        let due: Vec<((String, String), Config)> = {
            let mut shown = lock(&inner.typing);
            let keys: Vec<(String, String)> = shown
                .iter()
                .filter(|(_, typing)| typing.at.elapsed() >= TYPING_STOP)
                .map(|(key, _)| key.clone())
                .collect();
            keys.into_iter()
                .filter_map(|key| shown.remove(&key).map(|typing| (key, typing.config)))
                .collect()
        };
        for ((bridge, guid), config) in due {
            if let Err(error) = inner
                .api(&config)
                .delete(&format!("/chat/{}/typing", api::encode(&guid)))
            {
                tracing::debug!(
                    "iMessage bridge {bridge}: the typing indicator was not taken down: {}",
                    config.scrub(&error.text())
                );
            }
        }
        let mut shown = lock(&inner.typing);
        if shown.is_empty() {
            inner.typing_runs.store(false, Ordering::SeqCst);
            shown.shrink_to_fit();
            return;
        }
    }
}

/// The iMessage adapter. See the module notes.
#[derive(Clone, Default)]
pub struct BlueBubblesAdapter {
    inner: Arc<Inner>,
}

impl BlueBubblesAdapter {
    pub fn inner(&self) -> &Arc<Inner> {
        &self.inner
    }

    /// An adapter whose coordinator runs on `timing` (a test's quicker one).
    pub fn with_timing(timing: sync::Timing) -> Self {
        let adapter = Self::default();
        *lock(&adapter.inner.timing) = Some(timing);
        adapter
    }

    /// Read the message a webhook named soon, on the bridge's own thread, and answer the webhook.
    fn read_soon(&self, bridge: &BridgeInfo, guid: String, event: Option<String>) -> WebhookResponse {
        let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
            return WebhookResponse::text(503, "the server is starting");
        };
        let named = named::Named {
            guid,
            event: event.clone(),
        };
        if named::read_soon(&self.inner, &factory, &bridge.chat_bridge_id, named) {
            return outcome("queued");
        }
        // nothing reads it here: the event may come again
        if let Some(event) = event {
            replay_finish(&bridge.chat_bridge_id, &event, false);
        }
        outcome("later")
    }

    /// This node's coordinator, when one runs.
    pub fn coordinator(&self) -> Option<Arc<sync::Coordinator>> {
        lock(&self.inner.coordinator).clone()
    }
}

fn failed(reason: &str, error: impl Into<String>) -> DeliveryOutcome {
    DeliveryOutcome::Failed {
        reason_code: reason.to_string(),
        error: error.into(),
    }
}

/// A webhook's answer: what became of it.
fn outcome(outcome: &str) -> WebhookResponse {
    WebhookResponse::json(200, &json!({ "outcome": outcome }))
}

/// The guid of the message a webhook names, else the answer to one that names none the bridge takes.
fn named_by(bridge: &BridgeInfo, request: &WebhookRequest) -> Result<String, WebhookResponse> {
    if Config::of(&bridge.config).check().is_err() {
        return Err(outcome("notConnected"));
    }
    let body: Json =
        serde_json::from_slice(&request.body).map_err(|_| WebhookResponse::text(400, "the body is not JSON"))?;
    let kind = body.get("type").and_then(Json::as_str).unwrap_or_default();
    if !sync::WEBHOOK_EVENTS.contains(&kind) {
        return Err(outcome("ignored"));
    }
    body.get("data")
        .and_then(|data| data.get("guid"))
        .and_then(Json::as_str)
        .filter(|guid| api::valid_guid(guid))
        .map(str::to_string)
        .ok_or_else(|| outcome("ignored"))
}

/// The current context's entity facade.
fn current_facade() -> Option<EntityFacade> {
    ExecutionContext::with_current(|ec| ec.factory().entity()).flatten()
}

/// The chat guid of the mapping of `external_room_id`: its `externalThreadId`, else a direct room's default.
fn chat_guid_of(bridge: &BridgeInfo, external_room_id: &str) -> Option<String> {
    let room = Room::parse(external_room_id)?;
    let kept = current_facade().and_then(|facade| {
        facade
            .find("moqui.chat.ChatRoomBridge")
            .and_then(|find| {
                find.eq("chatBridgeId", Value::string(&bridge.chat_bridge_id))
                    .eq("externalRoomId", Value::string(external_room_id))
                    .eq("thruDate", Value::Null)
                    .disable_authz()
                    .list()
            })
            .ok()?
            .values()
            .iter()
            .find_map(|row| {
                row.get("externalThreadId")
                    .map(to_plain_string)
                    .filter(|id| !id.is_empty())
            })
    });
    kept.or_else(|| room.default_guid())
}

impl ChatBridgeAdapter for BlueBubblesAdapter {
    fn name(&self) -> &str {
        ADAPTER
    }

    fn capabilities(&self, bridge: &BridgeInfo) -> Capabilities {
        let config = Config::of(&bridge.config);
        let info = self.inner.info_for_capabilities(bridge, &config);
        let private = info.as_ref().is_some_and(ServerInfo::private_usable);
        let edits = info.as_ref().is_some_and(ServerInfo::edits);
        Capabilities {
            edit: edits,
            delete: edits,
            reaction: private,
            // a tempGuid is refused only while it is queued on the Mac
            idempotent: false,
            sends_per_minute: config.sends_per_minute,
            // end to end between Apple devices, decrypted on the Mac, and read by the bridge
            encryption: Encryption::BridgeDecrypted,
            group_max: 32,
            media_max_bytes: i64::try_from(MEDIA_CAP).unwrap_or(i64::MAX),
            // a person's Apple ID, not a proven sender here: no chat commands from it
            sender_verified: false,
            text_max: 0,
            relay_marks: false,
        }
    }

    fn keeps_status(&self) -> bool {
        true
    }

    fn signs_in_as_owner(&self) -> bool {
        true
    }

    fn start(&self, bridge: &BridgeInfo) -> Result<(), String> {
        let config = Config::of(&bridge.config);
        config.check()?;
        // every node of a cluster: the Mac read once, and the coordinator joined; the lease holder writes the status
        match self.inner.read_info(&bridge.chat_bridge_id, &config) {
            Ok(info) if !info.new_enough() => return Err(OLD_SERVER.to_string()),
            Ok(_) => {}
            Err(error) if error.unauthorized() => return Err(REFUSED.to_string()),
            Err(error) => tracing::info!(
                "iMessage bridge {}: its Mac did not answer at start: {}",
                bridge.chat_bridge_id,
                config.scrub(&error.text())
            ),
        }
        if !config.sync {
            return Ok(());
        }
        let Some(factory) = ExecutionContext::with_current(|ec| Arc::downgrade(ec.factory())) else {
            return Err("noContext: The iMessage bridge started outside a context".to_string());
        };
        sync::Coordinator::ensure(&self.inner, &factory)?.wake();
        Ok(())
    }

    fn stop(&self, chat_bridge_id: &str) {
        if let Some(coordinator) = self.coordinator() {
            coordinator.stop_bridge(chat_bridge_id);
        }
    }

    fn deliver(&self, bridge: &BridgeInfo, request: &DeliveryRequest) -> DeliveryOutcome {
        let config = Config::of(&bridge.config);
        if let Err(error) = config.check() {
            return DeliveryOutcome::Retry {
                error,
                not_connected: true,
            };
        }
        let Some(room) = Room::parse(&request.external_room_id) else {
            return failed("badMapping", "The room's mapping is not an iMessage chat");
        };
        // only the owner speaks for the Apple ID: no other local user sends as them
        let owner = config.owner.as_deref().unwrap_or_default();
        if request.sender_user_id.as_deref() != Some(owner) {
            return failed(
                "notBridgeOwner",
                format!("iMessages go from {owner}'s Apple ID only: it is theirs"),
            );
        }
        let Some(chat) = request
            .external_thread_id
            .clone()
            .filter(|guid| room_of_guid(guid).is_some())
            .or_else(|| room.default_guid())
        else {
            return failed("badMapping", "The group's chat on the Mac is not known yet");
        };
        let out = Outgoing {
            inner: &self.inner,
            bridge,
            config: &config,
            chat: &chat,
            request,
        };
        match request.kind {
            DeliveryKind::Message => out.send(),
            DeliveryKind::Reaction => out.tapback(true),
            DeliveryKind::Redaction if request.reaction_key.is_some() => out.tapback(false),
            DeliveryKind::Edit => out.change(false),
            DeliveryKind::Redaction => out.change(true),
        }
    }

    fn webhook(&self, bridge: &BridgeInfo, request: &WebhookRequest) -> WebhookResponse {
        if let Some(refused) = self.verify_webhook(bridge, request) {
            return refused;
        }
        let guid = match named_by(bridge, request) {
            Ok(guid) => guid,
            Err(answer) => return answer,
        };
        let event = self.webhook_event_id(bridge, request).map(|key| key.event_id);
        if let Some(event) = &event {
            match replay_take(&bridge.chat_bridge_id, event) {
                Ok(Replay::New) => {}
                Ok(Replay::Working | Replay::Done) => return outcome("duplicate"),
                Err(error) => {
                    // one that cannot be checked for a repeat is not worked; the catch-up takes the message
                    tracing::error!(
                        "iMessage bridge {}: a webhook could not be checked for a repeat: {error}",
                        bridge.chat_bridge_id
                    );
                    return WebhookResponse::text(503, "try again later");
                }
            }
        }
        self.read_soon(bridge, guid, event)
    }

    fn verify_webhook(&self, bridge: &BridgeInfo, request: &WebhookRequest) -> Option<WebhookResponse> {
        let config = Config::of(&bridge.config);
        let Some(secret) = config.webhook_secret.as_deref() else {
            return Some(WebhookResponse::not_signed());
        };
        // the secret in the URL's query; an edge node's queued request carries its digest instead
        (!request.secret_matches("secret", secret)).then(WebhookResponse::not_signed)
    }

    fn webhook_verification(&self) -> WebhookVerification {
        WebhookVerification::CoreQuery { parameter: "secret" }
    }

    fn webhook_verifiable(&self, bridge: &BridgeInfo) -> Result<(), String> {
        match Config::of(&bridge.config).webhook_secret {
            Some(_) => Ok(()),
            None => Err("the iMessage bridge has no webhookSecret".to_string()),
        }
    }

    fn webhook_event_id(&self, _bridge: &BridgeInfo, request: &WebhookRequest) -> Option<WebhookEventKey> {
        let body: Json = serde_json::from_slice(&request.body).ok()?;
        let kind = body.get("type").and_then(Json::as_str)?;
        let data = body.get("data")?;
        let guid = data
            .get("guid")
            .and_then(Json::as_str)
            .filter(|guid| api::valid_guid(guid))?;
        let time = |key: &str| {
            data.get(key)
                .and_then(Json::as_i64)
                .map(|at| at.to_string())
                .unwrap_or_default()
        };
        Some(WebhookEventKey {
            event_id: format!(
                "bb:{kind}:{guid}:{}:{}:{}:{}",
                time("dateEdited"),
                time("dateRetracted"),
                time("dateDelivered"),
                time("dateRead")
            ),
            conversation: None,
        })
    }

    fn apply_webhook(&self, bridge: &BridgeInfo, request: &WebhookRequest) -> WebhookResponse {
        match named_by(bridge, request) {
            // the edge node's queue took the event once
            Ok(guid) => self.read_soon(bridge, guid, None),
            Err(answer) => answer,
        }
    }

    fn fetch_media(&self, bridge: &BridgeInfo, url: &str, max_bytes: u64) -> Result<FetchedMedia, String> {
        let config = Config::of(&bridge.config);
        config.check()?;
        let Some(guid) = config.attachment_of(url) else {
            return Err("a file not on the bridge's Mac is not fetched".to_string());
        };
        self.inner
            .api(&config)
            .download(&guid, max_bytes.min(config.max_inbound_media_bytes))
    }

    fn typing(&self, bridge: &BridgeInfo, external_room_id: &str) -> Result<(), String> {
        let config = Config::of(&bridge.config);
        config.check()?;
        let private = self
            .inner
            .known_info(&bridge.chat_bridge_id, &config)
            .is_some_and(|info| info.private_usable());
        if !private {
            return Ok(());
        }
        let Some(chat) = chat_guid_of(bridge, external_room_id) else {
            return Ok(());
        };
        self.inner
            .typing(&bridge.chat_bridge_id, &config, &chat)
            .map_err(|error| {
                if error.private_api_refused() {
                    self.inner.private_api_off(&bridge.chat_bridge_id);
                }
                config.scrub(&error.text())
            })
    }

    fn read(&self, bridge: &BridgeInfo, external_room_id: &str, _remote_event_id: &str) -> Result<(), String> {
        let config = Config::of(&bridge.config);
        config.check()?;
        if !config.read_receipts {
            return Ok(());
        }
        let Some(chat) = chat_guid_of(bridge, external_room_id) else {
            return Ok(());
        };
        self.inner
            .api(&config)
            .post(&format!("/chat/{}/read", api::encode(&chat)), &json!({}))
            .map(|_| ())
            .map_err(|error| config.scrub(&error.text()))
    }
}

// ---- out ----

/// One delivery to the Mac.
struct Outgoing<'a> {
    inner: &'a Arc<Inner>,
    bridge: &'a BridgeInfo,
    config: &'a Config,
    /// The chat's guid on the Mac.
    chat: &'a str,
    request: &'a DeliveryRequest,
}

impl Outgoing<'_> {
    fn id(&self) -> &str {
        &self.bridge.chat_bridge_id
    }

    fn private_usable(&self) -> bool {
        self.inner
            .info_now(self.id(), self.config)
            .is_some_and(|info| info.private_usable())
    }

    /// A Private API call's failure: the Mac's refusal of the API marks it off at once.
    fn private_failure(&self, error: &ApiError) {
        if error.private_api_refused() {
            self.inner.private_api_off(self.id());
        }
    }

    /// A message: its text, then each file; the text's guid (else the first file's) is its remote id, and the other
    /// parts' guids are kept as its own, so their echoes are known.
    fn send(&self) -> DeliveryOutcome {
        let request = self.request;
        let text = request.text.as_deref().unwrap_or_default().trim().to_string();
        if text.is_empty() && request.attachments.is_empty() {
            return failed("emptyMessage", "An iMessage has text or a file");
        }
        for file in &request.attachments {
            if file.file_size.unwrap_or(0) > i64::try_from(MEDIA_CAP).unwrap_or(i64::MAX) {
                return failed(
                    "mediaTooLarge",
                    format!("A file to iMessage is at most {MEDIA_CAP} bytes"),
                );
            }
        }
        let api = self.inner.api(self.config);
        let mut sent: Vec<String> = Vec::new();
        // a part's failure: before anything went, by its class; after, uncertain (another try would send the rest twice)
        let lost = |sent: &[String], error: &ApiError, what: &str| -> DeliveryOutcome {
            if sent.is_empty() {
                error.outcome(what)
            } else {
                DeliveryOutcome::Uncertain {
                    error: format!(
                        "{what}, after {} of the message's parts went: {}",
                        sent.len(),
                        self.config.scrub(&error.text())
                    ),
                }
            }
        };
        if !text.is_empty() {
            let mut body = json!({"chatGuid": self.chat, "tempGuid": format!("{TEMP_GUID}{}", request.idempotency_key),
                "message": text, "method": "apple-script"});
            // an inline reply through the Private API; without it a reply goes as a plain message
            if let Some(target) = request
                .reply_to_remote_id
                .as_deref()
                .filter(|target| api::valid_guid(target))
            {
                if self.private_usable() {
                    body["method"] = json!("private-api");
                    body["selectedMessageGuid"] = json!(target);
                    body["partIndex"] = json!(0);
                }
            }
            match api.post("/message/text", &body) {
                Ok(answer) => match api::guid_of(&answer) {
                    Some(guid) => sent.push(guid),
                    None => {
                        return DeliveryOutcome::Uncertain {
                            error: "The Mac took the message and named no guid".to_string(),
                        }
                    }
                },
                Err(error) => {
                    self.private_failure(&error);
                    return error.outcome("The Mac did not send the message");
                }
            }
        }
        if !request.attachments.is_empty() {
            let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
                return DeliveryOutcome::Retry {
                    error: "no context to read the files in".to_string(),
                    not_connected: false,
                };
            };
            for (index, file) in request.attachments.iter().enumerate() {
                let Some(media) = delivery_file(&factory, self.id(), &file.chat_attachment_id) else {
                    if sent.is_empty() {
                        return failed("fileMissing", "A file of the message could not be read");
                    }
                    return DeliveryOutcome::Uncertain {
                        error: format!(
                            "A file of the message could not be read, after {} parts went",
                            sent.len()
                        ),
                    };
                };
                let temp = format!("{TEMP_GUID}{}-{}", request.idempotency_key, index + 1);
                match api.upload(self.chat, &temp, &media.file_name, &media.content_type, media.bytes) {
                    Ok(answer) => match api::guid_of(&answer) {
                        Some(guid) => sent.push(guid),
                        None => {
                            return DeliveryOutcome::Uncertain {
                                error: "The Mac took a file and named no guid".to_string(),
                            }
                        }
                    },
                    Err(error) => return lost(&sent, &error, "The Mac did not send a file of the message"),
                }
            }
        }
        let mut parts = sent.into_iter();
        let Some(first) = parts.next() else {
            return failed("emptyMessage", "An iMessage has text or a file");
        };
        let others: Vec<String> = parts.collect();
        if !others.is_empty() {
            self.keep_parts(&others);
        }
        DeliveryOutcome::Accepted { remote_event_id: first }
    }

    /// Keep the guids of a message's other parts (each file after the first) as its own, so their echoes from the Mac
    /// are known and a tapback on one finds the message.
    fn keep_parts(&self, guids: &[String]) {
        let Some(facade) = current_facade() else { return };
        let request = self.request;
        let now = moqui_core::user::stamp_value(jiff::Timestamp::now().as_millisecond());
        let mapping = facade
            .find("moqui.chat.ChatRoomBridge")
            .and_then(|find| {
                find.eq("chatBridgeId", Value::string(self.id()))
                    .eq("externalRoomId", Value::string(&request.external_room_id))
                    .eq("thruDate", Value::Null)
                    .disable_authz()
                    .list()
            })
            .ok()
            .and_then(|rows| {
                rows.values()
                    .iter()
                    .find_map(|row| row.get("chatRoomBridgeId").map(to_plain_string))
            });
        for guid in guids {
            let result = facade.make_value("moqui.chat.ChatEventExternal").and_then(|mut row| {
                row.set_sequenced_id_primary(&facade)?;
                row.set("chatRoomId", Value::string(&request.chat_room_id));
                row.set("eventSeq", Value::I64(request.event_seq));
                row.set("chatBridgeId", Value::string(self.id()));
                row.set("chatRoomBridgeId", mapping.clone().map_or(Value::Null, Value::string));
                row.set("externalRoomId", Value::string(&request.external_room_id));
                row.set("externalEventId", Value::string(guid));
                row.set("originEnumId", Value::string("CeoOutbound"));
                row.set("originDate", now.clone());
                row.set("createdDate", now.clone());
                row.create_if_missing(&facade)
            });
            if let Err(error) = result {
                tracing::warn!(
                    "iMessage bridge {}: part {guid} of {}::{} was not kept: {error}",
                    self.id(),
                    request.chat_room_id,
                    request.event_seq
                );
            }
        }
    }

    /// Our edit of `target` taken by the Mac at `at` (its `dateEdited`): the time of the message's last edit (its
    /// mapping's `lastEditOriginDate`), so an older edit from the iPhone coming later is stale (`process#InboundItem`),
    /// whether it comes before this edit's own echo or after. Moved only forward, in one conditional update, so a newer
    /// edit's time written at the same moment stays. A failure is logged.
    fn edited_at(&self, target: &str, at: i64) {
        use moqui_core::entity::Condition;
        let Some(facade) = current_facade() else { return };
        let result = facade.find("moqui.chat.ChatEventExternal").and_then(|find| {
            find.eq("chatBridgeId", Value::string(self.id()))
                .eq("externalRoomId", Value::string(&self.request.external_room_id))
                .eq("externalEventId", Value::string(target))
                .condition(Condition::or(vec![
                    Condition::is_null("lastEditOriginDate"),
                    Condition::less("lastEditOriginDate", moqui_core::user::stamp_value(at)),
                ]))
                .disable_authz()
                .update_all([("lastEditOriginDate".to_string(), moqui_core::user::stamp_value(at))])
        });
        if let Err(error) = result {
            tracing::warn!(
                "iMessage bridge {}: the edit time of {target} was not kept: {error}",
                self.id()
            );
        }
    }

    /// A tapback (`add`), or its removal: through the Private API, one of iMessage's six.
    fn tapback(&self, add: bool) -> DeliveryOutcome {
        if !self.private_usable() {
            return failed(
                "bridgeUnsupported",
                "Tapbacks need the Private API on the Mac (BlueBubbles' Private API, with its helper connected)",
            );
        }
        let request = self.request;
        let target = request.target_remote_id.as_deref().unwrap_or_default();
        let (message, name) = if add {
            let Some(name) = request.reaction_key.as_deref().and_then(tapback_of) else {
                return failed("reactionNotCarried", "iMessage carries six tapbacks: ❤️ 👍 👎 😂 ‼️ ❓");
            };
            (target.to_string(), name)
        } else {
            // the tapback this server sent: tb:<message>:<name>
            let mut parts = target.splitn(3, ':');
            match (parts.next(), parts.next(), parts.next()) {
                (Some("tb"), Some(message), Some(name)) if key_of_tapback(name).is_some() => {
                    let name = TAPBACKS
                        .iter()
                        .find(|(known, _)| *known == name)
                        .map_or("love", |(known, _)| known);
                    (message.to_string(), name)
                }
                _ => {
                    return failed(
                        "bridgeUnsupported",
                        "Only a tapback sent from here is taken back on iMessage",
                    )
                }
            }
        };
        if !api::valid_guid(&message) {
            return failed("badTarget", "Not an iMessage");
        }
        let reaction = if add { name.to_string() } else { format!("-{name}") };
        let body = json!({"chatGuid": self.chat, "selectedMessageGuid": message, "reaction": reaction, "partIndex": 0});
        match self.inner.api(self.config).post("/message/react", &body) {
            Ok(_) => DeliveryOutcome::Accepted {
                remote_event_id: if add {
                    format!("tb:{message}:{name}")
                } else {
                    format!("tb:{message}:-{name}")
                },
            },
            // a tapback twice changes nothing, so one whose answer was lost is sent again
            Err(ApiError::Lost(error)) => DeliveryOutcome::Retry {
                error: self.config.scrub(&error),
                not_connected: false,
            },
            Err(error) => {
                self.private_failure(&error);
                error.outcome("The Mac did not send the tapback")
            }
        }
    }

    /// An edit, or an unsend (`unsend`): through the Private API on macOS 13 or later. iMessage refuses an unsend after
    /// 2 minutes and an edit after 15: the Mac's error, `networkRefused`.
    fn change(&self, unsend: bool) -> DeliveryOutcome {
        let edits = self
            .inner
            .info_now(self.id(), self.config)
            .is_some_and(|info| info.edits());
        if !edits {
            return failed(
                "bridgeUnsupported",
                "Edit and unsend need the Private API on a Mac with macOS 13 or later",
            );
        }
        let request = self.request;
        let target = request.target_remote_id.as_deref().unwrap_or_default();
        if !api::valid_guid(target) {
            return failed("badTarget", "Not an iMessage");
        }
        let (path, body) = if unsend {
            (format!("/message/{target}/unsend"), json!({"partIndex": 0}))
        } else {
            let text = request.text.as_deref().unwrap_or_default().trim().to_string();
            if text.is_empty() {
                return failed("emptyMessage", "An edit has text");
            }
            (
                format!("/message/{target}/edit"),
                json!({"editedMessage": text, "backwardsCompatibilityMessage": format!("Edited to \u{201c}{text}\u{201d}"),
                    "partIndex": 0}),
            )
        };
        match self.inner.api(self.config).post(&path, &body) {
            Ok(answer) => DeliveryOutcome::Accepted {
                remote_event_id: if unsend {
                    format!("{target}:u")
                } else {
                    let answered = answer.get("dateEdited").and_then(Json::as_i64).filter(|at| *at > 0);
                    // the Mac's own time only: this server's clock is not the Mac's
                    if let Some(at) = answered {
                        self.edited_at(target, at);
                    }
                    let at = answered.unwrap_or_else(|| jiff::Timestamp::now().as_millisecond());
                    format!("{target}:e:{at}")
                },
            },
            // the same edit or unsend again changes nothing
            Err(ApiError::Lost(error) | ApiError::Unreached(error)) => DeliveryOutcome::Retry {
                error: self.config.scrub(&error),
                not_connected: false,
            },
            Err(ApiError::Status { status: 401, .. }) => DeliveryOutcome::Retry {
                error: REFUSED.to_string(),
                not_connected: true,
            },
            Err(error) => {
                self.private_failure(&error);
                failed(
                    "networkRefused",
                    format!(
                        "{}: {}",
                        if unsend {
                            "The Mac did not unsend it (iMessage allows 2 minutes)"
                        } else {
                            "The Mac did not edit it (iMessage allows 15 minutes)"
                        },
                        self.config.scrub(&error.text())
                    ),
                )
            }
        }
    }
}

// ---- check#Server ----

/// `org.moqui.chat.IMessageServices.check#Server`: whether the Mac at `serverUrl` answers `/server/info` with
/// `password` (`lanHttp`: an administrator's Mac on the server's network, over http to a private address; a test's
/// `allowInternalAddresses` off production): `ok`, `serverVersion`, `osVersion`, `privateApi`, else `reason` (`code:
/// text`). Never an error of its own: the caller says the reason.
///
/// # Errors
///
/// None: a refusal is `reason`.
pub fn check_server(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let text = |key: &str| {
        parameters
            .get(key)
            .map(to_plain_string)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    let flag = |key: &str| parameters.get(key).map(to_plain_string).as_deref() == Some("true");
    let config = Config::of(&json!({
        "serverUrl": text("serverUrl"),
        "password": text("password"),
        "ownerUserId": "check",
        "lanHttp": flag("lanHttp"),
        "allowInternalAddresses": flag("allowInternalAddresses"),
    }));
    let refused = |reason: String| {
        Ok(BTreeMap::from([
            ("ok".to_string(), Value::Bool(false)),
            ("reason".to_string(), Value::string(reason)),
        ]))
    };
    if let Err(reason) = config.check() {
        return refused(reason);
    }
    let inner = check_inner();
    match inner.api(&config).info() {
        Ok(info) if !info.new_enough() => refused(format!("{OLD_SERVER} (it has {})", info.server_version)),
        Ok(info) => Ok(BTreeMap::from([
            ("ok".to_string(), Value::Bool(true)),
            ("serverVersion".to_string(), Value::string(&info.server_version)),
            ("osVersion".to_string(), Value::string(&info.os_version)),
            ("privateApi".to_string(), Value::Bool(info.private_usable())),
        ])),
        Err(error) if error.unauthorized() => refused(REFUSED.to_string()),
        Err(error) => {
            let text = config.scrub(&error.text());
            if text.contains("internal address") || text.contains("link-local address") {
                refused("privateAddress: Ask an administrator to add a Mac on this server's network".to_string())
            } else {
                refused(format!("connectFailed: {text}"))
            }
        }
    }
}

/// The clients of `check#Server`, kept for the process.
fn check_inner() -> &'static Inner {
    static INNER: OnceLock<Inner> = OnceLock::new();
    INNER.get_or_init(Inner::default)
}

/// The adapter's Rust services.
pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, check_server)
}
