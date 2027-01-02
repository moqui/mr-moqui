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

//! What one node of a cluster does for each iMessage bridge it holds (plans/archive/Comms-Messaging2.md §5, "Capabilities,
//! start, health and the catch-up").
//!
//! - **The coordinator** ([`Coordinator`], one a node, a thread of its own, started by the first iMessage bridge's
//!   `start`): every [`Timing::pass`] it lists the iMessage bridges in one query (a bridge's configuration read again only
//!   when its row changed), claims or renews their leases in one pass ([`crate::lease::claim_all`], the rows
//!   `imessage:<bridge>`) and runs a round, on a thread of its own, for each bridge it holds whose round is due. A bridge
//!   another node holds runs nothing here, and a lease lost lets its session go, so the next holder registers the webhook
//!   again.
//! - **A round** ([`Session::round`], one at a time, so a test drives it with no thread):
//!   1. `/server/info`: the bridge's status (Connected, or Not connected with the error; below 1.9.10
//!      [`super::OLD_SERVER`]) and `ChatBridge.healthJson` (`serverVersion`, `osVersion`, `privateApi`,
//!      `helperConnected`, `imessageAddress`, `proxyService`, `webhook` on, or off and why, `checkedDate`);
//!   2. the webhook, when the lease was taken or its address or secret changed: the Mac's webhooks for this bridge's
//!      path deleted, then the address (`webhookUrl`, else `channels@public-url` and `/channels/<id>/webhook`, with
//!      `?secret=<webhookSecret>`) made for [`WEBHOOK_EVENTS`]; with `channels@webhooks-enabled` false or no address, only
//!      the deletes, and the catch-up alone brings messages;
//!   3. the catch-up: `message/query` from the bridge's mark (`ChatBridge.syncCursor`, the Mac's message time up to which
//!      every message was taken; a new bridge's starts `backfillDays` ago, so its first rounds are the backfill), oldest
//!      first, pages of [`PAGE`] (of [`SMALL_PAGE`] once one is too long), at most [`PAGES`] a round. The mark moves
//!      past a message only when it and every one before it was taken or left on purpose, so a held message of ours or a
//!      failure stops it; a repeat is dropped by its ids;
//!   4. hourly, the recheck ([`Session::recheck`]): the last day's messages again, one query of at most 1,000, for the
//!      edits, unsends and receipts a lost webhook carried (`message/query` filters by creation time, so the catch-up does
//!      not see them).
//!
//!   The next round is `syncMinutes` on, or a minute when the catch-up did not finish.

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use moqui_core::context::{framework_thread, ExecutionContextFactory};
use moqui_core::entity::{Condition, EntityFacade, EntityValue};
use moqui_core::service::chat_bridge::{note_status, of_open_accounts, BridgeInfo};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::{lock, wait_timeout_while};
use serde_json::{json, Value as Json};

use super::api::{encode, ApiError, ServerInfo};
use super::events::{Inbound, Taken};
use super::{address_refusal, Config, Inner, BRIDGE_TYPE, OLD_SERVER, REFUSED};

const BRIDGE: &str = "moqui.chat.ChatBridge";
/// The lock rows' prefix: `imessage:<bridge>`.
const PREFIX: &str = "imessage";
/// The webhook events the bridge registers on the Mac.
pub const WEBHOOK_EVENTS: [&str; 4] = [
    "new-message",
    "updated-message",
    "message-send-error",
    "group-name-change",
];
/// A catch-up page: BlueBubbles' most.
pub const PAGE: usize = 1000;
/// A page once the Mac's answer was too long.
const SMALL_PAGE: usize = 50;
/// The most pages a round.
pub const PAGES: usize = 10;
/// How often the last day's messages are read again.
const RECHECK_EVERY: i64 = 3_600_000;
/// How far back the recheck reads.
pub const RECHECK_MILLIS: i64 = 24 * 3_600_000;
/// The rounds a message may fail in before the mark moves past it (logged as an error naming it), so one message that
/// always fails does not hold every later round at the same mark (AGENTS.md, failure tolerance). A held message of ours
/// is not counted: it is decided once it is old enough.
pub const FAILED_ROUNDS: u32 = 3;
/// The next round soon, when the catch-up did not finish.
const SYNC_AGAIN: Duration = Duration::from_secs(60);
const DAY: i64 = 86_400_000;

/// Where the webhook goes: the conf's `channels@webhooks-enabled` and `channels@public-url`, or a test's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebhookSettings {
    pub enabled: bool,
    /// No trailing `/`.
    pub public_url: Option<String>,
}

impl WebhookSettings {
    /// The conf's, read now.
    pub fn of_conf() -> Self {
        let setting = moqui_core::context::conf_env::setting;
        let public = setting("channels@public-url");
        let public = public.trim().trim_end_matches('/');
        Self {
            enabled: setting("channels@webhooks-enabled").trim() == "true",
            public_url: (public.starts_with("https://") || public.starts_with("http://")).then(|| public.to_string()),
        }
    }
}

/// How a node's coordinator is timed: the defaults, or a test's.
#[derive(Clone, Debug)]
pub struct Timing {
    /// How often it lists the bridges and claims their leases.
    pub pass: Duration,
    /// How long a claim lasts.
    pub lease: Duration,
    /// The most bridges a node holds.
    pub node_max: usize,
    /// A test's webhook settings, else the conf's.
    pub webhooks: Option<WebhookSettings>,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            pass: Duration::from_secs(15),
            lease: Duration::from_secs(120),
            node_max: 50,
            webhooks: None,
        }
    }
}

// ---- a bridge as a round sees it ----

/// A bridge as the coordinator last read it: its configuration, status, last error and mark.
#[derive(Clone, Debug)]
pub struct Slot {
    pub info: BridgeInfo,
    pub status: String,
    pub error: Option<String>,
    pub stamp: Option<String>,
}

fn text(row: &EntityValue, field: &str) -> Option<String> {
    row.get(field).map(to_plain_string).filter(|text| !text.is_empty())
}

/// Bridge `bridge_id` read whole (its `configJson` decrypted). None when there is no such bridge.
///
/// # Errors
///
/// When the row cannot be read.
pub fn slot_of(facade: &EntityFacade, bridge_id: &str) -> Result<Option<Slot>, LibError> {
    let row = facade
        .find(BRIDGE)?
        .eq("chatBridgeId", Value::string(bridge_id))
        .disable_authz()
        .one()?;
    Ok(row.map(|row| Slot {
        info: BridgeInfo {
            chat_bridge_id: bridge_id.to_string(),
            type_enum_id: text(&row, "typeEnumId").unwrap_or_default(),
            adapter_name: text(&row, "adapterName").unwrap_or_default(),
            name: text(&row, "name").unwrap_or_default(),
            config: text(&row, "configJson")
                .and_then(|config| serde_json::from_str(&config).ok())
                .unwrap_or(Json::Null),
        },
        status: text(&row, "statusId").unwrap_or_default(),
        error: text(&row, "lastError"),
        stamp: text(&row, "lastUpdatedStamp"),
    }))
}

/// Set fields of bridge `bridge_id`'s row; a failure is logged.
fn set_fields(facade: &EntityFacade, bridge_id: &str, fields: Vec<(String, Value)>) {
    let result = facade.find(BRIDGE).and_then(|find| {
        find.eq("chatBridgeId", Value::string(bridge_id))
            .disable_authz()
            .update_all(fields)
    });
    if let Err(error) = result {
        tracing::warn!("iMessage bridge {bridge_id}: its row was not kept: {error}");
    }
}

/// The bridge's mark: the Mac's message time up to which every message was taken.
fn cursor_of(facade: &EntityFacade, bridge_id: &str) -> Option<i64> {
    facade
        .find(BRIDGE)
        .and_then(|find| {
            find.eq("chatBridgeId", Value::string(bridge_id))
                .select_field("syncCursor")
                .use_cache(false)
                .disable_authz()
                .one()
        })
        .ok()
        .flatten()
        .and_then(|row| text(&row, "syncCursor"))
        .and_then(|cursor| cursor.parse::<i64>().ok())
}

/// The address the bridge's webhook is made at on the Mac, with its secret, else why there is none: as the Mac's own
/// address, https, or http to a private address of a bridge with `lanHttp` ([`address_refusal`]).
pub fn webhook_address(config: &Config, bridge_id: &str, settings: &WebhookSettings) -> Result<String, String> {
    if !settings.enabled {
        return Err("webhooks are off on this server (channels@webhooks-enabled)".to_string());
    }
    let Some(secret) = config.webhook_secret.as_deref() else {
        return Err("the bridge has no webhookSecret".to_string());
    };
    let base = match (&config.webhook_url, &settings.public_url) {
        (Some(url), _) => url.clone(),
        (None, Some(public)) => format!("{public}/channels/{bridge_id}/webhook"),
        (None, None) => return Err("this server has no public address (channels@public-url)".to_string()),
    };
    if let Some(refused) = address_refusal(&base, config.lan_http, config.allow_internal) {
        return Err(if refused.starts_with("notHttps") {
            "the webhook's address (the bridge's webhookUrl, or channels@public-url) is not https: its secret and the \
             messages would go in clear text"
                .to_string()
        } else {
            refused
        });
    }
    let separator = if base.contains('?') { '&' } else { '?' };
    Ok(format!("{base}{separator}secret={}", encode(secret)))
}

// ---- a session ----

/// What a round did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Round {
    /// The messages stored.
    pub taken: usize,
    /// Whether the catch-up reached the Mac's newest message with nothing held or failed.
    pub complete: bool,
}

/// One bridge's rounds, on the node that holds it. See the module notes.
#[derive(Debug, Default)]
pub struct Session {
    fingerprint: String,
    /// The webhook the Mac has, as this session made it: the address, or none wanted. Unset until the first round.
    registered: Option<Option<String>>,
    /// The webhook's state for the health line: on, or off and why.
    webhook: Option<Result<(), String>>,
    /// When the last day was read again (epoch milliseconds).
    rechecked: Option<i64>,
    /// What the session last wrote of the status, until the bridge's row agrees.
    noted: Option<(bool, Option<String>)>,
    /// A test's webhook settings, else the conf's.
    webhooks: Option<WebhookSettings>,
    /// A test's page size, else [`PAGE`].
    page: Option<usize>,
    /// The rounds each message failed in, by its guid: past [`FAILED_ROUNDS`] the mark moves past it.
    failures: HashMap<String, u32>,
}

impl Session {
    pub fn new() -> Self {
        Self::default()
    }

    /// A session with a test's webhook settings.
    pub fn with_webhooks(webhooks: Option<WebhookSettings>) -> Self {
        Self {
            webhooks,
            ..Self::default()
        }
    }

    /// The same session with pages of `page` messages (a test's smaller ones).
    #[must_use]
    pub fn paged(mut self, page: usize) -> Self {
        self.page = Some(page.clamp(1, PAGE));
        self
    }

    fn page(&self) -> usize {
        self.page.unwrap_or(PAGE)
    }

    /// Keep the bridge's status, unless its row says so already.
    fn note(&mut self, facade: &EntityFacade, slot: &Slot, connected: bool, error: Option<String>) {
        let status = if connected { "CbsConnected" } else { "CbsNotConnected" };
        let row_says = slot.status == status
            && match &error {
                None => slot.error.is_none(),
                Some(error) => slot.error.as_ref() == Some(error),
            };
        let wanted = (connected, error);
        if row_says || self.noted.as_ref() == Some(&wanted) {
            return;
        }
        // connected clears the last error
        let error = if connected {
            Some(String::new())
        } else {
            wanted.1.clone()
        };
        note_status(facade, &slot.info.chat_bridge_id, connected, error.as_deref());
        self.noted = Some(wanted);
    }

    /// One round at `now` (epoch milliseconds). See the module notes.
    pub fn round(&mut self, inner: &Inner, facade: &EntityFacade, slot: &Slot, now: i64) -> Round {
        let config = Config::of(&slot.info.config);
        let id = slot.info.chat_bridge_id.clone();
        let fingerprint = config.fingerprint();
        if fingerprint != self.fingerprint {
            self.fingerprint = fingerprint;
            self.registered = None;
            self.noted = None;
        }
        let incomplete = Round {
            taken: 0,
            complete: false,
        };
        if let Err(error) = config.check() {
            self.note(facade, slot, false, Some(error));
            return incomplete;
        }
        let info = match inner.read_info(&id, &config) {
            Ok(info) => info,
            Err(error) => {
                let text = if error.unauthorized() {
                    REFUSED.to_string()
                } else {
                    format!("connectFailed: {}", config.scrub(&error.text()))
                };
                tracing::warn!("iMessage bridge {id}: its Mac did not answer: {text}");
                self.note(facade, slot, false, Some(text));
                return incomplete;
            }
        };
        if !info.new_enough() {
            self.note(
                facade,
                slot,
                false,
                Some(format!("{OLD_SERVER} (it has {})", info.server_version)),
            );
            self.keep_health(facade, &id, &info, now);
            return incomplete;
        }
        self.note(facade, slot, true, None);
        self.register(inner, &config, &id);
        self.keep_health(facade, &id, &info, now);
        let round = self.catch_up(inner, facade, slot, &config, now);
        match self.rechecked {
            // the first recheck an hour after the session starts: the catch-up covers what was made since the mark
            None => self.rechecked = Some(now),
            Some(at) if now.saturating_sub(at) >= RECHECK_EVERY => {
                self.recheck(inner, facade, slot, now);
            }
            Some(_) => {}
        }
        round
    }

    /// The webhook: made on the Mac when it changed (see the module notes); the Mac's old ones for this bridge go.
    fn register(&mut self, inner: &Inner, config: &Config, id: &str) {
        let settings = self.webhooks.clone().unwrap_or_else(WebhookSettings::of_conf);
        let wanted = webhook_address(config, id, &settings);
        let target = wanted.as_ref().ok().cloned();
        if self.registered.as_ref() == Some(&target) {
            return;
        }
        let api = inner.api(config);
        let path = format!("/channels/{id}/webhook");
        let base = config.webhook_url.clone();
        let ours = |url: &str| url.contains(&path) || base.as_deref().is_some_and(|base| url.starts_with(base));
        let hooks = match api.webhooks() {
            Ok(hooks) => hooks,
            Err(error) => {
                let text = config.scrub(&error.text());
                tracing::warn!("iMessage bridge {id}: the Mac's webhooks were not read: {text}");
                self.webhook = Some(Err(format!("the Mac's webhooks were not read: {text}")));
                return;
            }
        };
        let mut there = false;
        for (hook, url) in hooks {
            if target.as_deref() == Some(url.as_str()) && !there {
                there = true;
                continue;
            }
            if ours(&url) {
                if let Err(error) = api.delete(&format!("/webhook/{}", encode(&hook))) {
                    tracing::warn!(
                        "iMessage bridge {id}: an old webhook on the Mac was not deleted: {}",
                        config.scrub(&error.text())
                    );
                }
            }
        }
        if let Some(url) = &target {
            if !there {
                if let Err(error) = api.post("/webhook", &json!({"url": url, "events": WEBHOOK_EVENTS})) {
                    let text = config.scrub(&error.text());
                    tracing::warn!("iMessage bridge {id}: the webhook was not made on the Mac: {text}");
                    self.webhook = Some(Err(format!("the webhook was not made on the Mac: {text}")));
                    return;
                }
                tracing::info!("iMessage bridge {id}: its webhook is on the Mac");
            }
        }
        self.webhook = Some(wanted.map(|_| ()));
        self.registered = Some(target);
    }

    /// `ChatBridge.healthJson`, for System › Chat Bridges and Settings › Chat.
    fn keep_health(&self, facade: &EntityFacade, id: &str, info: &ServerInfo, now: i64) {
        let webhook = match &self.webhook {
            Some(Ok(())) => json!({"on": true}),
            Some(Err(reason)) => json!({"on": false, "reason": reason}),
            None => json!({"on": false, "reason": "not set yet"}),
        };
        let health = json!({"serverVersion": info.server_version, "osVersion": info.os_version,
            "privateApi": info.private_api, "helperConnected": info.helper_connected,
            "imessageAddress": info.detected_imessage, "proxyService": info.proxy_service, "webhook": webhook,
            "checkedDate": now});
        set_fields(
            facade,
            id,
            vec![("healthJson".to_string(), Value::string(health.to_string()))],
        );
    }

    /// The catch-up from the bridge's mark (see the module notes).
    fn catch_up(&mut self, inner: &Inner, facade: &EntityFacade, slot: &Slot, config: &Config, now: i64) -> Round {
        let id = &slot.info.chat_bridge_id;
        let start = match cursor_of(facade, id) {
            Some(cursor) => cursor,
            None => {
                // a new bridge: its backfill
                let start = now.saturating_sub(config.backfill_days.saturating_mul(DAY));
                set_fields(
                    facade,
                    id,
                    vec![("syncCursor".to_string(), Value::string(start.to_string()))],
                );
                start
            }
        };
        let inbound = Inbound::new(inner, facade, &slot.info, config, now);
        let api = inner.api(config);
        let mut cursor = start;
        let mut stopped = false;
        let mut reached = false;
        let mut taken = 0;
        let mut size = self.page();
        let mut offset = 0;
        for _ in 0..PAGES {
            let list = match api.query(start, offset, size) {
                Ok(list) => list,
                // long messages, or many people in their chats: fewer a page, and one too long alone is left
                Err(ApiError::TooLong) if size > 1 => {
                    size = if size > SMALL_PAGE { SMALL_PAGE } else { 1 };
                    continue;
                }
                Err(ApiError::TooLong) => {
                    tracing::error!("iMessage bridge {id}: a message is too long to read and is left");
                    offset += 1;
                    size = self.page();
                    continue;
                }
                Err(error) => {
                    tracing::warn!(
                        "iMessage bridge {id}: the catch-up stopped: {}",
                        config.scrub(&error.text())
                    );
                    break;
                }
            };
            for message in &list {
                let created = message.get("dateCreated").and_then(Json::as_i64).unwrap_or(0);
                let mut outcome = std::panic::catch_unwind(AssertUnwindSafe(|| inbound.apply(message, false)))
                    .unwrap_or(Taken::Failed);
                let guid = message
                    .get("guid")
                    .and_then(Json::as_str)
                    .unwrap_or_default()
                    .to_string();
                if outcome == Taken::Failed {
                    let rounds = self.failures.entry(guid.clone()).or_insert(0);
                    *rounds += 1;
                    if *rounds >= FAILED_ROUNDS {
                        tracing::error!(
                            "iMessage bridge {id}: message {guid} failed in {rounds} rounds and is left; the catch-up goes on \
                             past it"
                        );
                        self.failures.remove(&guid);
                        outcome = Taken::Left;
                    }
                } else {
                    self.failures.remove(&guid);
                }
                match outcome {
                    Taken::Stored | Taken::Left => {
                        if outcome == Taken::Stored {
                            taken += 1;
                        }
                        if !stopped {
                            cursor = cursor.max(created);
                        }
                    }
                    // the mark stays before it; the rest goes on, and a repeat is dropped by its ids
                    Taken::Held | Taken::Failed => stopped = true,
                }
            }
            if list.len() < size {
                reached = true;
                break;
            }
            offset += list.len();
        }
        if cursor != start {
            set_fields(
                facade,
                id,
                vec![("syncCursor".to_string(), Value::string(cursor.to_string()))],
            );
        }
        Round {
            taken,
            complete: reached && !stopped,
        }
    }

    /// The last day's messages again (see the module notes), as many as one full page holds, in smaller pages when the
    /// Mac's answer is too long: the count stored.
    pub fn recheck(&mut self, inner: &Inner, facade: &EntityFacade, slot: &Slot, now: i64) -> usize {
        self.rechecked = Some(now);
        let config = Config::of(&slot.info.config);
        let inbound = Inbound::new(inner, facade, &slot.info, &config, now);
        let id = &slot.info.chat_bridge_id;
        let api = inner.api(&config);
        let start = now.saturating_sub(RECHECK_MILLIS);
        let (mut offset, mut size, mut stored) = (0, self.page(), 0);
        while offset < self.page() {
            let list = match api.query(start, offset, size) {
                Ok(list) => list,
                Err(ApiError::TooLong) if size > 1 => {
                    size = if size > SMALL_PAGE { SMALL_PAGE } else { 1 };
                    continue;
                }
                Err(ApiError::TooLong) => {
                    tracing::error!("iMessage bridge {id}: a message is too long to read again and is left");
                    offset += 1;
                    size = SMALL_PAGE;
                    continue;
                }
                Err(error) => {
                    tracing::warn!(
                        "iMessage bridge {id}: the last day was not read again: {}",
                        config.scrub(&error.text())
                    );
                    break;
                }
            };
            stored += list
                .iter()
                .filter(|message| {
                    std::panic::catch_unwind(AssertUnwindSafe(|| inbound.apply(message, false)))
                        .is_ok_and(|taken| taken == Taken::Stored)
                })
                .count();
            offset += list.len();
            if list.len() < size {
                break;
            }
            // past the one that was long
            size = size.max(SMALL_PAGE.min(self.page()));
        }
        stored
    }
}

// ---- the coordinator ----

/// A bridge the coordinator knows: its last read, its session, whether a round runs and when the next is due.
struct Known {
    slot: Arc<Mutex<Slot>>,
    session: Arc<Mutex<Session>>,
    running: Arc<AtomicBool>,
    due: Arc<Mutex<Instant>>,
}

#[derive(Default)]
struct State {
    known: HashMap<String, Known>,
    held: HashSet<String>,
    /// When a claim last went through.
    claimed: Option<Instant>,
}

/// A node's iMessage coordinator. See the module notes.
pub struct Coordinator {
    member: String,
    stop: AtomicBool,
    woken: Mutex<bool>,
    signal: Condvar,
    state: Mutex<State>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

static NEXT: AtomicU64 = AtomicU64::new(1);

impl Coordinator {
    /// This node's coordinator for `inner`, started when none runs (or the last one ended).
    ///
    /// # Errors
    ///
    /// When its thread cannot be made.
    pub fn ensure(inner: &Arc<Inner>, weak: &Weak<ExecutionContextFactory>) -> Result<Arc<Self>, String> {
        let mut slot = lock(&inner.coordinator);
        if let Some(running) = slot.as_ref() {
            let alive = lock(&running.thread)
                .as_ref()
                .is_some_and(|handle| !handle.is_finished());
            if alive && !running.stop.load(Ordering::SeqCst) {
                return Ok(Arc::clone(running));
            }
        }
        let factory = weak
            .upgrade()
            .ok_or_else(|| "noContext: the server is stopping".to_string())?;
        let instance =
            moqui_core::cluster::instance_id(&factory).unwrap_or_else(|| format!("node-{}", std::process::id()));
        // a token of this coordinator's own: an older one's release never frees its leases
        let token = (u64::from(std::process::id()) << 20)
            ^ NEXT.fetch_add(1, Ordering::SeqCst)
            ^ jiff::Timestamp::now().as_millisecond().unsigned_abs();
        let instance: String = instance.chars().take(48).collect();
        let coordinator = Arc::new(Self {
            member: format!("{instance}#{:x}", token & 0xff_ffff_ffff),
            stop: AtomicBool::new(false),
            woken: Mutex::new(false),
            signal: Condvar::new(),
            state: Mutex::new(State::default()),
            thread: Mutex::new(None),
        });
        let running = Arc::clone(&coordinator);
        let inner_weak = Arc::downgrade(inner);
        let factory_weak = weak.clone();
        let handle = std::thread::Builder::new()
            .name("moqui-imessage".to_string())
            .spawn(framework_thread(move || running.run(&inner_weak, &factory_weak)))
            .map_err(|error| format!("noThread: the iMessage coordinator did not start: {error}"))?;
        *lock(&coordinator.thread) = Some(handle);
        *slot = Some(Arc::clone(&coordinator));
        Ok(coordinator)
    }

    /// The bridges it holds now.
    pub fn held(&self) -> HashSet<String> {
        lock(&self.state).held.clone()
    }

    /// Run a pass now.
    pub fn wake(&self) {
        *lock(&self.woken) = true;
        self.signal.notify_all();
    }

    /// Forget bridge `bridge_id` (disabled); the next pass lets its lease lapse.
    pub fn stop_bridge(&self, bridge_id: &str) {
        let mut state = lock(&self.state);
        state.known.remove(bridge_id);
        state.held.remove(bridge_id);
        drop(state);
        self.wake();
    }

    /// Stop it, letting its leases go.
    pub fn stop_all(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.wake();
        let handle = lock(&self.thread).take();
        if let Some(handle) = handle {
            if handle.thread().id() != std::thread::current().id() {
                let _ = handle.join();
            }
        }
    }

    fn run(&self, inner: &Weak<Inner>, weak: &Weak<ExecutionContextFactory>) {
        loop {
            if self.stop.load(Ordering::SeqCst) {
                break;
            }
            let pass = {
                let Some(factory) = weak.upgrade() else { break };
                if factory.is_shutting_down() {
                    break;
                }
                let Some(inner) = inner.upgrade() else { break };
                let Some(facade) = factory.entity() else { break };
                let context = factory.new_context();
                let _entered = context.enter();
                let _authz = context.disable_authz();
                let timing = inner.timing();
                // a panic in a pass is logged, and the next pass runs
                let worked = std::panic::catch_unwind(AssertUnwindSafe(|| self.pass(&inner, weak, &facade, &timing)));
                if worked.is_err() {
                    tracing::error!("iMessage: the coordinator's pass failed; the next one runs as usual");
                }
                timing.pass
            };
            let guard = lock(&self.woken);
            let (mut guard, _) = wait_timeout_while(&self.signal, guard, pass, |woken| {
                !*woken && !self.stop.load(Ordering::SeqCst)
            });
            *guard = false;
        }
        lock(&self.state).known.clear();
        lock(&self.state).held.clear();
        if let Some(factory) = weak.upgrade() {
            if let Some(facade) = factory.entity() {
                let context = factory.new_context();
                let _entered = context.enter();
                let _authz = context.disable_authz();
                if let Err(error) = crate::lease::release_all(&facade, PREFIX, &self.member) {
                    tracing::warn!("iMessage: the coordinator's leases were not let go: {error}");
                }
            }
        }
    }

    /// One pass: the bridges, their leases, their rounds.
    fn pass(&self, inner: &Arc<Inner>, weak: &Weak<ExecutionContextFactory>, facade: &EntityFacade, timing: &Timing) {
        let rows = match facade.find(BRIDGE).and_then(|find| {
            find.eq("typeEnumId", Value::string(BRIDGE_TYPE))
                .condition(Condition::or(vec![
                    Condition::is_null("statusId"),
                    Condition::not_equals("statusId", Value::string("CbsDisabled")),
                ]))
                .select_field("chatBridgeId")
                .select_field("ownerUserId")
                .select_field("statusId")
                .select_field("lastError")
                .select_field("lastUpdatedStamp")
                .disable_authz()
                .list()
                .and_then(|rows| of_open_accounts(facade, rows.into_values()))
        }) {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!("iMessage: the bridges were not listed: {error}");
                return;
            }
        };
        let mut state = lock(&self.state);
        let listed: HashSet<String> = rows.iter().filter_map(|row| text(row, "chatBridgeId")).collect();
        state.known.retain(|id, _| listed.contains(id));
        let mut candidates: Vec<String> = Vec::new();
        for row in &rows {
            let Some(id) = text(row, "chatBridgeId") else { continue };
            let stamp = text(row, "lastUpdatedStamp");
            let fresh = state
                .known
                .get(&id)
                .is_some_and(|known| lock(&known.slot).stamp == stamp && stamp.is_some());
            if fresh {
                if let Some(known) = state.known.get(&id) {
                    let mut slot = lock(&known.slot);
                    slot.status = text(row, "statusId").unwrap_or_default();
                    slot.error = text(row, "lastError");
                }
            } else {
                match slot_of(facade, &id) {
                    Ok(Some(read)) => match state.known.get(&id) {
                        Some(known) => *lock(&known.slot) = read,
                        None => {
                            state.known.insert(
                                id.clone(),
                                Known {
                                    slot: Arc::new(Mutex::new(read)),
                                    session: Arc::new(Mutex::new(Session::with_webhooks(timing.webhooks.clone()))),
                                    running: Arc::new(AtomicBool::new(false)),
                                    due: Arc::new(Mutex::new(Instant::now())),
                                },
                            );
                        }
                    },
                    Ok(None) => continue,
                    Err(error) => {
                        tracing::warn!("iMessage bridge {id} was not read: {error}");
                        continue;
                    }
                }
            }
            let config = state
                .known
                .get(&id)
                .map(|known| Config::of(&lock(&known.slot).info.config));
            if config.is_some_and(|config| config.sync && config.check().is_ok()) {
                candidates.push(id);
            }
        }
        candidates.sort();
        let held =
            match crate::lease::claim_all(facade, PREFIX, &candidates, &self.member, timing.node_max, timing.lease) {
                Ok(held) => {
                    state.claimed = Some(Instant::now());
                    held
                }
                Err(error) => {
                    tracing::warn!("iMessage: the bridges' leases were not claimed: {error}");
                    if state.claimed.is_some_and(|at| at.elapsed() < timing.lease * 2 / 3) {
                        state.held.clone()
                    } else {
                        HashSet::new()
                    }
                }
            };
        let was_held = state.held.clone();
        for (id, known) in &mut state.known {
            let holds = held.contains(id) && candidates.contains(id);
            if !holds {
                // the next holder registers the webhook again
                if was_held.contains(id) {
                    tracing::info!("iMessage bridge {id}: this node no longer holds it");
                }
                if !known.running.load(Ordering::SeqCst) {
                    *lock(&known.session) = Session::with_webhooks(timing.webhooks.clone());
                }
                continue;
            }
            if known.running.load(Ordering::SeqCst) || Instant::now() < *lock(&known.due) {
                continue;
            }
            known.running.store(true, Ordering::SeqCst);
            let (inner, weak) = (Arc::downgrade(inner), weak.clone());
            let (slot, session, running, due) = (
                Arc::clone(&known.slot),
                Arc::clone(&known.session),
                Arc::clone(&known.running),
                Arc::clone(&known.due),
            );
            let spawned = std::thread::Builder::new()
                .name(format!("moqui-imessage-{id}"))
                .spawn(framework_thread(move || {
                    work(&inner, &weak, &slot, &session, &due);
                    running.store(false, Ordering::SeqCst);
                }));
            if let Err(error) = spawned {
                known.running.store(false, Ordering::SeqCst);
                tracing::error!("iMessage bridge {id}: its round did not start: {error}");
            }
        }
        state.held = held;
    }
}

/// A held bridge's round, on a thread of its own; the next is due `syncMinutes` on, or in a minute.
fn work(
    inner: &Weak<Inner>,
    weak: &Weak<ExecutionContextFactory>,
    slot: &Mutex<Slot>,
    session: &Mutex<Session>,
    due: &Mutex<Instant>,
) {
    let Some(factory) = weak.upgrade() else { return };
    let Some(inner) = inner.upgrade() else { return };
    let Some(facade) = factory.entity() else { return };
    let current = lock(slot).clone();
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let now = jiff::Timestamp::now().as_millisecond();
    let config = Config::of(&current.info.config);
    let every = Duration::from_secs(config.sync_minutes.saturating_mul(60));
    let next = match std::panic::catch_unwind(AssertUnwindSafe(|| lock(session).round(&inner, &facade, &current, now)))
    {
        Ok(round) if round.complete => every,
        Ok(_) => SYNC_AGAIN.min(every),
        Err(_) => {
            tracing::error!("iMessage bridge {}: its round failed", current.info.chat_bridge_id);
            SYNC_AGAIN
        }
    };
    *lock(due) = Instant::now() + next;
}
