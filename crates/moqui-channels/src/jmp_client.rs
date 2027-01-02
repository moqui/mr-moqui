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

//! A JMP number whose JID is kept on another server (plans/archive/JMP-Chat.md J6): the `sms-jmp-client` adapter signs in to
//! that account as an XMPP app does ([`moqui_xmpp::client`]), and the number's texts come and go on that stream instead
//! of this server's federation. Everything else is the `sms-jmp` adapter's ([`crate::jmp`]): the pair rooms, the bot
//! room, the SMS core's checks, receipts and files.
//!
//! - **Config** (`configJson`, kept encrypted): `jid` and `password` (an app password where the server has them),
//!   `number`, `gateway` (`cheogram.com`); optionally `host` and `port` (else the domain's SRV records), `directTls`,
//!   `caPem` (a CA the server's certificate is checked against besides the public roots, for a private server or a
//!   test) and `allowInternalAddresses` (a test's; ignored on a production instance).
//! - **One connection a bridge in a cluster**: the node holding its lease (`NamedLock` scope `EdgeSender` `jmp-client:<bridge>`,
//!   [`crate::lease`]; at most `chat@jmp-client-node-max` a node) runs its session on a thread of its own, started
//!   again when the bridge's settings change. A send on another node, or while the session is not signed in, is tried
//!   again until it reaches the holder's queue (not connected).
//! - **In**: messages from the gateway, and `received` carbons of them (one the person's other apps were sent), as the
//!   `sms-jmp` adapter takes them; a server ping is answered. A `sent` carbon (a text from the person's own phone, or
//!   another app of theirs) is stored in its room as the bridge owner's message and not sent again (`ownerEcho`,
//!   JMP-Chat2 JC1). An error answering a sent text fails its delivery.
//! - **Catch-up**: the account's archive (XEP-0313) after the last archive id taken, kept on the bot room's mapping
//!   (`ChatRoomBridge.syncCursor`, `JmpServices.store#SyncCursor`), so it holds across a restart; with none, since the
//!   stream dropped, and for a session that starts since the bridge's last status date (the person's account was closed,
//!   or the server down). Pages of [`CATCH_UP_MAX`], [`CATCH_UP_PAGES`] of them at once and the next ones after
//!   [`CATCH_UP_PAUSE`]. An archived text has the archive's time, and an old one notifies nobody. Until the archive has no
//!   more, only what came from it moves the kept id on ([`Cursor`]), so a session that ends before leaves the rest for
//!   the next.
//! - **Out**: the `sms-jmp` adapter's message, from the bound JID, accepted once it is written to the stream ([`Text`]);
//!   one still waiting when the session ends is tried again. Its files through the account's HTTP upload
//!   (XEP-0363), as this server's own file addresses need not be public.
//! - **Requests** ([`request`]): an iq sent on a connected session and its answer waited for (JMP's account commands,
//!   `jmp_commands`, and the upload's).
//! - **Calls** (JMP-Chat2 JC2): while signed in, the session is the bridge's `moqui_core::comms::BridgeLink`; the
//!   gateway's Jingle iqs and JMI messages (direct, or in a `received` carbon, as a proposal to the bare JID comes to a
//!   resource of negative priority) go to this process's SIP engine (`moqui_core::comms::jingle_to_engine`), which
//!   answers on the link. A call from anyone but the gateway is the person's other apps'.
//! - **Trace**: at `trace` on this module every stanza in and out is logged, a form's private fields (passwords) left
//!   out; the sign-in's SASL is not logged. A capture stays in the local log.

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_core::service::chat_bridge::{
    of_open_accounts, BridgeInfo, Capabilities, ChatBridgeAdapter, DeliveryOutcome, DeliveryRequest, FetchedMedia,
};
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::{lock, wait_timeout_while};
use moqui_xmpp::client::{self, ClientConfig, ClientError, Place};
use moqui_xmpp::minidom::Element;
use moqui_xmpp::session::xml::attr;
use serde_json::Value as Json;
use tokio::sync::mpsc;

use crate::jmp::{self, Account, Stanza};

/// The adapter's name.
pub const ADAPTER: &str = "sms-jmp-client";
/// The lease rows' prefix.
const LEASE: &str = "jmp-client";
/// How long a lease holds without a renewal, and how often a coordinator's pass runs.
const LEASE_FOR: Duration = Duration::from_secs(60);
const PASS_EVERY: Duration = Duration::from_secs(15);
/// The waits between a session's reconnects: doubling to the last.
const BACKOFF: [u64; 5] = [2, 5, 15, 30, 60];
/// How long a whole sign-in may take, TLS to the binding, whatever the other server sends meanwhile.
const SIGN_IN: Duration = Duration::from_secs(60);
/// How many archived messages a catch-up's page reads, how many pages it reads one after the other, and how long it waits
/// then, or when the archive asks to be left alone for now.
const CATCH_UP_MAX: u32 = 200;
const CATCH_UP_PAGES: u32 = 5;
const CATCH_UP_PAUSE: Duration = Duration::from_secs(60);
/// How long an upload's slot and its PUT may take.
const UPLOAD_WAIT: Duration = Duration::from_secs(20);
const UPLOAD_PUT: Duration = Duration::from_secs(120);
/// How long a text waits for the session to write it before it is tried again later.
const TEXT_WAIT: Duration = Duration::from_secs(15);
/// How long the account's server may take to take a stanza; past it the session ends.
const WRITE_WAIT: Duration = Duration::from_secs(30);
/// How long one service of the account's server may take to say what it is.
const SERVICE_WAIT: Duration = Duration::from_secs(5);

/// A connected session as other threads reach it: its outbox, its iqs waiting for answers, the JID it is bound to, and
/// the account's upload service once found.
pub(crate) struct Link {
    outbox: mpsc::UnboundedSender<Element>,
    pending: Mutex<HashMap<String, std::sync::mpsc::Sender<Element>>>,
    bound: String,
    upload: Mutex<Option<(String, u64)>>,
}

/// The connected sessions of this node, by bridge.
static LINKS: std::sync::LazyLock<Mutex<HashMap<String, Arc<Link>>>> = std::sync::LazyLock::new(Mutex::default);

/// The connected session of bridge `bridge_id` on this node.
pub(crate) fn link(bridge_id: &str) -> Option<Arc<Link>> {
    lock(&LINKS).get(bridge_id).cloned()
}

impl moqui_core::comms::BridgeLink for Link {
    fn bound(&self) -> String {
        self.bound.clone()
    }

    fn send(&self, stanza_xml: &str) -> Result<(), String> {
        let stanza = stanza_xml
            .parse::<Element>()
            .map_err(|_| "a stanza that is not well formed".to_string())?;
        trace("out", &stanza);
        self.outbox
            .send(stanza)
            .map_err(|_| "the account's session stopped".to_string())
    }
}

impl Link {
    /// Send `iq` and wait up to `wait` for its answer (a result or an error).
    ///
    /// # Errors
    ///
    /// The session stopped, or no answer came in time.
    pub(crate) fn request(&self, iq: Element, wait: Duration) -> Result<Element, String> {
        let id = attr(&iq, "id");
        if id.is_empty() {
            return Err("an iq asked for needs an id".to_string());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        lock(&self.pending).insert(id.clone(), tx);
        trace("out", &iq);
        if self.outbox.send(iq).is_err() {
            lock(&self.pending).remove(&id);
            return Err("the account's session stopped".to_string());
        }
        let answer = rx.recv_timeout(wait);
        lock(&self.pending).remove(&id);
        answer.map_err(|_| "no answer in time".to_string())
    }

    /// The answer to a waiting iq: handed to its waiter (true), or not one (false).
    fn answered(&self, stanza: &Element) -> bool {
        if stanza.name() != "iq" || !matches!(attr(stanza, "type").as_str(), "result" | "error") {
            return false;
        }
        match lock(&self.pending).remove(&attr(stanza, "id")) {
            Some(waiter) => {
                let _ = waiter.send(stanza.clone());
                true
            }
            None => false,
        }
    }
}

/// Send `iq` on bridge `bridge_id`'s session on this node and wait up to `wait` for its answer.
///
/// # Errors
///
/// `notConnected` when no session of the bridge is connected on this node; else as [`Link::request`].
pub(crate) fn request(bridge_id: &str, iq: Element, wait: Duration) -> Result<Element, String> {
    link(bridge_id)
        .ok_or_else(|| "notConnected: the account's session is not connected on this node".to_string())?
        .request(iq, wait)
}

/// Log `stanza` at `trace`, a form's private fields and passwords left out.
fn trace(direction: &str, stanza: &Element) {
    if tracing::enabled!(tracing::Level::TRACE) {
        tracing::trace!("JMP client {direction}: {}", String::from(&redacted(stanza)));
    }
}

/// `stanza` with the values of its data forms' private fields (`text-private`, or a var or label naming a password)
/// replaced.
pub(crate) fn redacted(stanza: &Element) -> Element {
    let mut copy = stanza.clone();
    redact(&mut copy);
    copy
}

fn redact(element: &mut Element) {
    if element.is("field", moqui_xmpp::ns::DATA) {
        let private = attr(element, "type") == "text-private"
            || attr(element, "var").to_lowercase().contains("password")
            || attr(element, "label").to_lowercase().contains("password");
        if private {
            for value in element.children_mut() {
                if value.is("value", moqui_xmpp::ns::DATA) {
                    *value = Element::builder("value", moqui_xmpp::ns::DATA)
                        .append("[redacted]")
                        .build();
                }
            }
            return;
        }
    }
    for child in element.children_mut() {
        redact(child);
    }
}

/// Where a text handed to a session is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handed {
    /// In the session's outbox.
    Waiting,
    /// The session writes it.
    Writing,
    /// Whoever sent it waits no more: it is not written.
    GivenUp,
}

/// What became of a text the session took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Written {
    Whole,
    /// Its first stanza did not go.
    Not,
    /// Some of its stanzas went.
    Part,
}

/// A text for a session to write, with its files' links, and who waits to hear of it.
struct Text {
    stanzas: Vec<Element>,
    handed: Arc<Mutex<Handed>>,
    written: std::sync::mpsc::Sender<Written>,
}

/// Move `handed` from waiting to `next`; false when it no longer waits.
fn hand(handed: &Mutex<Handed>, next: Handed) -> bool {
    let mut now = lock(handed);
    let waits = *now == Handed::Waiting;
    if waits {
        *now = next;
    }
    waits
}

/// Give `stanzas` to the session of `outbox` and wait until it wrote them; the outcome of delivery `id`.
fn send_text(outbox: &mpsc::UnboundedSender<Text>, stanzas: Vec<Element>, id: &str) -> DeliveryOutcome {
    use std::sync::mpsc::RecvTimeoutError;
    let retry = |error: &str| DeliveryOutcome::Retry {
        error: error.to_string(),
        not_connected: true,
    };
    let (written, outcome) = std::sync::mpsc::channel();
    let handed = Arc::new(Mutex::new(Handed::Waiting));
    let text = Text {
        stanzas,
        handed: Arc::clone(&handed),
        written,
    };
    if outbox.send(text).is_err() {
        return retry("the account's session stopped");
    }
    let mut heard = outcome.recv_timeout(TEXT_WAIT);
    if heard == Err(RecvTimeoutError::Timeout) {
        if hand(&handed, Handed::GivenUp) {
            return retry("the account's session is busy");
        }
        heard = outcome.recv_timeout(WRITE_WAIT);
    }
    match heard {
        Ok(Written::Whole) => DeliveryOutcome::Accepted {
            remote_event_id: id.to_string(),
        },
        Ok(Written::Not) => retry("the account's session ended before the text went"),
        // the session ended with it in its outbox
        Err(RecvTimeoutError::Disconnected) if *lock(&handed) == Handed::Waiting => {
            retry("the account's session ended before the text went")
        }
        Ok(Written::Part) | Err(_) => DeliveryOutcome::Uncertain {
            error: "the account's session ended while the text went".to_string(),
        },
    }
}

/// Write `stanza`, within [`WRITE_WAIT`].
async fn write<S>(writer: &mut client::ClientWriter<S>, stanza: &Element) -> Result<(), ClientError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    tokio::time::timeout(WRITE_WAIT, writer.send(stanza))
        .await
        .unwrap_or_else(|_| Err(ClientError::Io("the account's server takes nothing".to_string())))
}

/// Write `text`, unless its sender gave it up, and tell them what became of it.
async fn write_text<S>(writer: &mut client::ClientWriter<S>, text: Text) -> Result<(), ClientError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    if !hand(&text.handed, Handed::Writing) {
        return Ok(());
    }
    for (index, stanza) in text.stanzas.iter().enumerate() {
        trace("out", stanza);
        if let Err(error) = write(writer, stanza).await {
            let _ = text.written.send(if index == 0 { Written::Not } else { Written::Part });
            return Err(error);
        }
    }
    let _ = text.written.send(Written::Whole);
    Ok(())
}

/// A running session's handle: its outbox and its stop.
struct Running {
    outbox: mpsc::UnboundedSender<Text>,
    stop: Arc<AtomicBool>,
    /// Whether it is signed in now: only then does it take a text.
    connected: Arc<AtomicBool>,
    /// The bridge as it was started: a changed account gets a session of its own.
    bridge: BridgeInfo,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Inner {
    sessions: Mutex<HashMap<String, Running>>,
    coordinator: Mutex<Option<Arc<Coordinator>>>,
}

/// The adapter of a JMP number whose JID is on another server.
#[derive(Default)]
pub struct JmpClientAdapter {
    inner: Arc<Inner>,
}

/// The client config of a bridge's account.
struct Login {
    account: Account,
    jid: String,
    password: String,
    place: Option<Place>,
    ca_pem: String,
    allow_internal: bool,
}

impl Login {
    fn of(bridge: &BridgeInfo) -> Result<Login, String> {
        let account = Account::of(bridge)?;
        let text = |key: &str| {
            bridge
                .config
                .get(key)
                .and_then(Json::as_str)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        };
        let jid = text("jid").to_lowercase();
        if !jid.contains('@') || jid.contains('/') {
            return Err("a JMP client bridge's config names its account's bare JID (jid)".to_string());
        }
        let password = text("password");
        if password.is_empty() {
            return Err("a JMP client bridge's config names its account's password".to_string());
        }
        let host = text("host");
        let port = bridge
            .config
            .get("port")
            .and_then(Json::as_u64)
            .and_then(|port| u16::try_from(port).ok());
        let direct = bridge.config.get("directTls").and_then(Json::as_bool).unwrap_or(false);
        Ok(Login {
            account,
            jid,
            password,
            place: (!host.is_empty()).then(|| Place {
                host,
                port: port.unwrap_or(if direct { 5223 } else { 5222 }),
                direct,
            }),
            ca_pem: text("caPem"),
            // a test's, which a production instance ignores, as every other adapter does
            allow_internal: !moqui_core::web::is_production()
                && bridge
                    .config
                    .get("allowInternalAddresses")
                    .and_then(Json::as_bool)
                    .unwrap_or(false),
        })
    }

    fn tls(&self) -> Result<Arc<rustls::ClientConfig>, String> {
        use rustls::pki_types::pem::PemObject;
        let mut roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        if !self.ca_pem.is_empty() {
            for cert in rustls::pki_types::CertificateDer::pem_slice_iter(self.ca_pem.as_bytes()) {
                let cert = cert.map_err(|err| format!("caPem: {err}"))?;
                roots.add(cert).map_err(|err| format!("caPem: {err}"))?;
            }
        }
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        Ok(Arc::new(
            rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .map_err(|err| err.to_string())?
                .with_root_certificates(roots)
                .with_no_client_auth(),
        ))
    }
}

impl ChatBridgeAdapter for JmpClientAdapter {
    fn name(&self) -> &str {
        ADAPTER
    }

    fn capabilities(&self, bridge: &BridgeInfo) -> Capabilities {
        jmp::capabilities(bridge)
    }

    fn signs_in_as_owner(&self) -> bool {
        true
    }

    /// The session's: signed in, or why not.
    fn keeps_status(&self) -> bool {
        true
    }

    /// Check the config, and run this node's coordinator, which takes the bridge's lease and its session.
    fn start(&self, bridge: &BridgeInfo) -> Result<(), String> {
        Login::of(bridge)?;
        let factory = moqui_core::context::ExecutionContext::with_current(|ec| Arc::downgrade(ec.factory()))
            .ok_or_else(|| "noContext: the server is stopping".to_string())?;
        Coordinator::ensure(&self.inner, &factory)?.wake();
        Ok(())
    }

    fn deliver(&self, bridge: &BridgeInfo, request: &DeliveryRequest) -> DeliveryOutcome {
        let login = match Login::of(bridge) {
            Ok(login) => login,
            Err(error) => {
                return DeliveryOutcome::Failed {
                    reason_code: "badBridge".to_string(),
                    error,
                }
            }
        };
        let outbox = lock(&self.inner.sessions)
            .get(&bridge.chat_bridge_id)
            .filter(|running| running.connected.load(Ordering::SeqCst) && running.bridge.config == bridge.config)
            .map(|running| running.outbox.clone());
        let bridge_id = bridge.chat_bridge_id.clone();
        let links = |request: &DeliveryRequest| upload_all(&bridge_id, &login, request);
        jmp::deliver_from(bridge, request, &login.account, &login.jid, links, |stanzas, id| {
            let Some(outbox) = &outbox else {
                return DeliveryOutcome::Retry {
                    error: "the account's session is not connected on this node".to_string(),
                    not_connected: true,
                };
            };
            let parsed: Result<Vec<Element>, _> = stanzas.iter().map(|stanza| stanza.parse::<Element>()).collect();
            match parsed {
                Ok(stanzas) => send_text(outbox, stanzas, id),
                Err(_) => DeliveryOutcome::Failed {
                    reason_code: "bridgeUnsupported".to_string(),
                    error: "a stanza that is not well formed".to_string(),
                },
            }
        })
    }

    fn fetch_media(&self, bridge: &BridgeInfo, url: &str, max_bytes: u64) -> Result<FetchedMedia, String> {
        jmp::fetch(bridge, url, max_bytes)
    }
}

/// One node's coordinator of the client bridges: their leases, and a session for each held.
struct Coordinator {
    member: String,
    stop: AtomicBool,
    woken: Mutex<bool>,
    signal: Condvar,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Coordinator {
    fn ensure(inner: &Arc<Inner>, weak: &Weak<ExecutionContextFactory>) -> Result<Arc<Coordinator>, String> {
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
        let token = jiff::Timestamp::now().as_nanosecond().unsigned_abs() & 0xff_ffff_ffff;
        let coordinator = Arc::new(Coordinator {
            member: format!("{}#{token:x}", instance.chars().take(48).collect::<String>()),
            stop: AtomicBool::new(false),
            woken: Mutex::new(false),
            signal: Condvar::new(),
            thread: Mutex::new(None),
        });
        let running = Arc::clone(&coordinator);
        let (inner_weak, factory_weak) = (Arc::downgrade(inner), weak.clone());
        let handle = std::thread::Builder::new()
            .name("moqui-jmp-client".to_string())
            .spawn(move || running.run(&inner_weak, &factory_weak))
            .map_err(|error| format!("noThread: the JMP client coordinator did not start: {error}"))?;
        *lock(&coordinator.thread) = Some(handle);
        *slot = Some(Arc::clone(&coordinator));
        Ok(coordinator)
    }

    fn wake(&self) {
        *lock(&self.woken) = true;
        self.signal.notify_all();
    }

    fn run(&self, inner: &Weak<Inner>, weak: &Weak<ExecutionContextFactory>) {
        while !self.stop.load(Ordering::SeqCst) {
            {
                let (Some(factory), Some(inner)) = (weak.upgrade(), inner.upgrade()) else {
                    break;
                };
                if factory.is_shutting_down() {
                    break;
                }
                let Some(facade) = factory.entity() else { break };
                let context = factory.new_context();
                let _entered = context.enter();
                let _authz = context.disable_authz();
                let worked = std::panic::catch_unwind(AssertUnwindSafe(|| self.pass(&inner, weak, &facade)));
                if worked.is_err() {
                    tracing::error!("JMP client: the coordinator's pass failed; the next one runs as usual");
                }
            }
            let guard = lock(&self.woken);
            let (mut guard, _) = wait_timeout_while(&self.signal, guard, PASS_EVERY, |woken| {
                !*woken && !self.stop.load(Ordering::SeqCst)
            });
            *guard = false;
        }
        if let Some(inner) = inner.upgrade() {
            for (_, running) in lock(&inner.sessions).drain() {
                running.stop.store(true, Ordering::SeqCst);
            }
        }
    }

    /// One pass: the client bridges not disabled, the leases this node holds, a session for each.
    fn pass(&self, inner: &Arc<Inner>, weak: &Weak<ExecutionContextFactory>, facade: &EntityFacade) {
        let bridges = match client_bridges(facade) {
            Ok(bridges) => bridges,
            Err(error) => {
                tracing::error!("JMP client: the bridges were not read: {error}");
                return;
            }
        };
        let ids: Vec<String> = bridges.iter().map(|bridge| bridge.chat_bridge_id.clone()).collect();
        let node_max = moqui_core::context::conf_env::setting("chat@jmp-client-node-max")
            .parse::<usize>()
            .unwrap_or(50);
        let held: HashSet<String> =
            match crate::lease::claim_all(facade, LEASE, &ids, &self.member, node_max, LEASE_FOR) {
                Ok(held) => held,
                Err(error) => {
                    tracing::error!("JMP client: the leases were not claimed: {error}");
                    return;
                }
            };
        let mut sessions = lock(&inner.sessions);
        // sessions this node no longer holds, whose thread ended or whose account changed stop
        sessions.retain(|id, running| {
            let same = bridges
                .iter()
                .any(|bridge| bridge.chat_bridge_id == *id && bridge.config == running.bridge.config);
            let runs = running.thread.as_ref().is_some_and(|thread| !thread.is_finished());
            let keep = same && runs && held.contains(id);
            if !keep {
                running.stop.store(true, Ordering::SeqCst);
            }
            keep
        });
        for bridge in bridges
            .into_iter()
            .filter(|bridge| held.contains(&bridge.chat_bridge_id))
        {
            if sessions.contains_key(&bridge.chat_bridge_id) {
                continue;
            }
            match start_session(bridge.clone(), weak.clone()) {
                Ok(running) => {
                    sessions.insert(bridge.chat_bridge_id.clone(), running);
                }
                Err(error) => tracing::error!("JMP client bridge {}: {error}", bridge.chat_bridge_id),
            }
        }
    }
}

/// The client bridges neither disabled nor held: a person's own is held while their account here is closed.
fn client_bridges(facade: &EntityFacade) -> Result<Vec<BridgeInfo>, moqui_lib::error::Error> {
    let rows = facade
        .find("moqui.chat.ChatBridge")?
        .eq("adapterName", Value::string(ADAPTER))
        .disable_authz()
        .list()?;
    let mut bridges = Vec::new();
    for row in &of_open_accounts(facade, rows.into_values())? {
        let id = row.get("chatBridgeId").map(to_plain_string).unwrap_or_default();
        if row.get("statusId").map(to_plain_string).as_deref() == Some("CbsDisabled") {
            continue;
        }
        if let Some((bridge, _)) = moqui_core::service::chat_bridge::bridge_row(facade, &id)? {
            bridges.push(bridge);
        }
    }
    Ok(bridges)
}

/// Start bridge `bridge`'s session thread.
fn start_session(bridge: BridgeInfo, weak: Weak<ExecutionContextFactory>) -> Result<Running, String> {
    let login = Login::of(&bridge)?;
    let (outbox, inbox) = mpsc::unbounded_channel();
    let stop = Arc::new(AtomicBool::new(false));
    let connected = Arc::new(AtomicBool::new(false));
    let started = bridge.clone();
    let state = SessionState {
        stop: Arc::clone(&stop),
        connected: Arc::clone(&connected),
    };
    let thread = std::thread::Builder::new()
        .name("moqui-jmp-session".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(runtime) => runtime,
                Err(error) => {
                    tracing::error!("JMP client bridge {}: no runtime: {error}", bridge.chat_bridge_id);
                    return;
                }
            };
            runtime.block_on(session_loop(bridge, login, inbox, state, weak));
        })
        .map_err(|error| format!("its session's thread did not start: {error}"))?;
    Ok(Running {
        outbox,
        stop,
        connected,
        bridge: started,
        thread: Some(thread),
    })
}

/// What a session's thread shares with its [`Running`].
struct SessionState {
    stop: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
}

/// Keep the account's session up until stopped: connect, sign in, catch up, then stanzas both ways.
async fn session_loop(
    bridge: BridgeInfo,
    login: Login,
    mut inbox: mpsc::UnboundedReceiver<Text>,
    state: SessionState,
    weak: Weak<ExecutionContextFactory>,
) {
    let SessionState { stop, connected } = state;
    let mut failures = 0usize;
    // when the stream dropped, until the archive gave what came since: for the first session, when the bridge's status last
    // changed (its person's account was closed, or an earlier session ended), and the bridge's row keeps it as that
    let mut dropped_at = with_context(&weak, |facade| status_date(facade, &bridge)).flatten();
    // the failure its status says
    let mut noted = String::new();
    while !stop.load(Ordering::SeqCst) {
        let run = run_once(&bridge, &login, &mut inbox, (&stop, &connected), &weak, &mut dropped_at).await;
        if connected.swap(false, Ordering::SeqCst) {
            dropped_at.get_or_insert_with(jiff::Timestamp::now);
            failures = 0;
            noted.clear();
        }
        // what it did not write is tried again by whoever sent it, who hears now
        while inbox.try_recv().is_ok() {}
        if let Err(error) = run {
            let error = error.to_string();
            // the same failure again is not written again: its status keeps the time the stream dropped
            if error != noted {
                tracing::warn!("JMP client bridge {}: {error}", bridge.chat_bridge_id);
                note_status(&weak, &bridge, false, Some(&error), dropped_at);
                noted = error;
            }
            failures += 1;
        }
        let wait = BACKOFF[failures.min(BACKOFF.len() - 1)];
        let until = Instant::now() + Duration::from_secs(wait);
        while Instant::now() < until && !stop.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}

/// One session: until it drops (an error) or is stopped (`Ok`). `dropped_at`, when the one before dropped, is none once
/// the archive gave what came since.
async fn run_once(
    bridge: &BridgeInfo,
    login: &Login,
    inbox: &mut mpsc::UnboundedReceiver<Text>,
    (stop, connected): (&AtomicBool, &AtomicBool),
    weak: &Weak<ExecutionContextFactory>,
    dropped_at: &mut Option<jiff::Timestamp>,
) -> Result<(), ClientError> {
    let since = *dropped_at;
    let config = ClientConfig {
        jid: login.jid.clone(),
        password: login.password.clone(),
        resource: "moqui".to_string(),
        tls: login.tls().map_err(ClientError::Protocol)?,
        timeout: Duration::from_secs(20),
    };
    let domain = login.jid.rsplit('@').next().unwrap_or("").to_string();
    let places = match &login.place {
        Some(place) => vec![place.clone()],
        None => client::places(&domain, &SystemResolver::default()).await,
    };
    let mut last = ClientError::Io(format!("no place to connect to for {domain}"));
    let mut session = None;
    for place in &places {
        match connect(place, login.allow_internal).await {
            Ok(stream) => match tokio::time::timeout(SIGN_IN, client::sign_in(stream, place, &config)).await {
                Ok(Ok(signed_in)) => {
                    session = Some(signed_in);
                    break;
                }
                Ok(Err(error @ ClientError::Auth(_))) => return Err(error),
                Ok(Err(error)) => last = error,
                Err(_) => last = ClientError::Timeout,
            },
            Err(error) => last = ClientError::Io(error),
        }
    }
    let Some(session) = session else { return Err(last) };
    tracing::info!(
        "JMP client bridge {}: signed in as {}",
        bridge.chat_bridge_id,
        session.bound
    );
    note_status(weak, bridge, true, None, since);
    let (mut reader, mut writer) = (session.reader, session.writer);
    // reachable from other threads while connected: its requests' answers come back on this stream
    let (outbox, mut requests) = mpsc::unbounded_channel();
    let link = Arc::new(Link {
        outbox,
        pending: Mutex::default(),
        bound: session.bound.clone(),
        upload: Mutex::default(),
    });
    lock(&LINKS).insert(bridge.chat_bridge_id.clone(), Arc::clone(&link));
    moqui_core::comms::install_bridge_link(
        &bridge.chat_bridge_id,
        Arc::clone(&link) as Arc<dyn moqui_core::comms::BridgeLink>,
    );
    let _registered = Registered(bridge.chat_bridge_id.clone(), Arc::clone(&link));
    connected.store(true, Ordering::SeqCst);
    // what came while the stream was down, from the account's archive: after the last archive id taken, else since the
    // stream dropped
    let mut catch_up = CatchUp::default();
    let mut cursor = Cursor::of(with_context(weak, |_| sync_cursor(bridge)).flatten());
    if cursor.kept.is_some() || since.is_some() {
        let (query, query_id) = client::mam_query(
            cursor.kept.as_deref(),
            since.map(|since| since.to_string()).as_deref(),
            CATCH_UP_MAX,
        );
        catch_up = CatchUp {
            iq: attr(&query, "id"),
            query: query_id,
            since,
            by_cursor: cursor.kept.is_some(),
            pages: 1,
            ..CatchUp::default()
        };
        cursor.catching_up = true;
        trace("out", &query);
        write(&mut writer, &query).await?;
    }
    loop {
        if stop.load(Ordering::SeqCst) {
            // the texts it took go before it ends
            connected.store(false, Ordering::SeqCst);
            while let Ok(text) = inbox.try_recv() {
                write_text(&mut writer, text).await?;
            }
            writer.close().await;
            return Ok(());
        }
        tokio::select! {
            stanza = reader.next() => {
                let stanza = stanza?;
                trace("in", &stanza);
                if link.answered(&stanza) {
                    continue;
                }
                // a call's stanza: the SIP engine's
                if let Some(answer) = jingle_of(&bridge.chat_bridge_id, &login.jid, &login.account, &stanza) {
                    if let Some(answer) = answer {
                        trace("out", &answer);
                        write(&mut writer, &answer).await?;
                    }
                    continue;
                }
                // the end of a catch-up's page: its next page, a pause, or done
                if !catch_up.iq.is_empty() && stanza.name() == "iq" && attr(&stanza, "id") == catch_up.iq {
                    if let Some(next) = catch_up.next(&stanza, cursor.kept.as_deref()) {
                        trace("out", &next);
                        write(&mut writer, &next).await?;
                    } else if catch_up.again.is_none() {
                        if let Some(id) = cursor.caught_up() {
                            with_context(weak, |_| store_sync_cursor(bridge, &id));
                        }
                        // one the archive refused is asked again from the same time at the next start
                        if !catch_up.is_refused && dropped_at.take().is_some() {
                            note_caught_up(weak, bridge);
                        }
                    }
                    continue;
                }
                let taken = take(weak, bridge, login, &session.bound, &stanza, &catch_up.query);
                if let Some(answer) = taken.answer {
                    trace("out", &answer);
                    write(&mut writer, &answer).await?;
                }
                if let Some(id) = taken.cursor.and_then(|id| cursor.took(id, taken.archived)) {
                    with_context(weak, |_| store_sync_cursor(bridge, &id));
                    // the archive goes on after this one from now on, also after a restart
                    if taken.archived && cursor.catching_up && !catch_up.has_taken {
                        catch_up.has_taken = true;
                        if dropped_at.take().is_some() {
                            note_caught_up(weak, bridge);
                        }
                    }
                }
            }
            out = inbox.recv() => {
                let Some(text) = out else { return Ok(()) };
                write_text(&mut writer, text).await?;
            }
            out = requests.recv() => {
                if let Some(out) = out {
                    write(&mut writer, &out).await?;
                }
            }
            () = tokio::time::sleep(Duration::from_millis(500)) => {
                if let Some(next) = catch_up.resume(Instant::now()) {
                    trace("out", &next);
                    write(&mut writer, &next).await?;
                }
            }
        }
    }
}

/// The last archive id taken, as it is kept: while a catch-up goes on what the archive gives moves it on, and what comes
/// live waits for the catch-up's end, as the texts between are not here yet.
#[derive(Default)]
struct Cursor {
    kept: Option<String>,
    catching_up: bool,
    live: Option<String>,
}

impl Cursor {
    fn of(kept: Option<String>) -> Self {
        Self {
            kept,
            ..Self::default()
        }
    }

    /// A message with archive id `id` was taken, from the archive or live: the id to keep now, if it moved on.
    fn took(&mut self, id: String, archived: bool) -> Option<String> {
        if self.catching_up && !archived {
            self.live = Some(id);
            return None;
        }
        self.keep(id)
    }

    /// The archive has no more: the last live one's id, if any came meanwhile.
    fn caught_up(&mut self) -> Option<String> {
        self.catching_up = false;
        self.live.take().and_then(|id| self.keep(id))
    }

    fn keep(&mut self, id: String) -> Option<String> {
        if self.kept.as_deref() == Some(id.as_str()) {
            return None;
        }
        self.kept = Some(id.clone());
        Some(id)
    }
}

/// A connected session's link, taken out of [`LINKS`] when its run ends.
struct Registered(String, Arc<Link>);

impl Drop for Registered {
    fn drop(&mut self) {
        let mut links = lock(&LINKS);
        if links.get(&self.0).is_some_and(|link| Arc::ptr_eq(link, &self.1)) {
            links.remove(&self.0);
        }
        let installed: Arc<dyn moqui_core::comms::BridgeLink> =
            Arc::clone(&self.1) as Arc<dyn moqui_core::comms::BridgeLink>;
        moqui_core::comms::remove_bridge_link(&self.0, &installed);
        // whoever waits for an answer is told now, not at its timeout
        lock(&self.1.pending).clear();
    }
}

/// A catch-up in progress: its iq's id, its query's id, how it started, and whether it gave a message yet.
#[derive(Default)]
struct CatchUp {
    iq: String,
    query: String,
    since: Option<jiff::Timestamp>,
    by_cursor: bool,
    has_taken: bool,
    /// The archive refused it.
    is_refused: bool,
    pages: u32,
    /// The query to go on with, and when: the catch-up pauses.
    again: Option<(Instant, Element, String)>,
}

impl CatchUp {
    /// The archive's answer to the catch-up's iq: the next page's query while the archive has more (after the last id
    /// taken), or by the time the stream dropped when the cursor was not known to it; `None` when it pauses
    /// ([`Self::resume`]) or is done. An id kept before is one the archive did not know, while it is asked by the time and
    /// gave nothing yet.
    fn next(&mut self, answer: &Element, cursor: Option<&str>) -> Option<Element> {
        let cursor = cursor.filter(|_| self.by_cursor || self.has_taken);
        let query = if attr(answer, "type") == "error" {
            let error = answer.get_child("error", moqui_xmpp::ns::CLIENT);
            if error.is_some_and(|error| attr(error, "type") == "wait") {
                let since = self.since.map(|since| since.to_string());
                return self.pause(client::mam_query(cursor, since.as_deref(), CATCH_UP_MAX));
            }
            // a cursor the archive no longer has: since the stream dropped, if known
            if !self.by_cursor {
                tracing::warn!("JMP client: the account's archive refused the catch-up");
                self.is_refused = true;
                return self.done();
            }
            let Some(since) = self.since else {
                tracing::warn!("JMP client: the account's archive does not know the catch-up's cursor");
                return self.done();
            };
            self.by_cursor = false;
            client::mam_query(None, Some(&since.to_string()), CATCH_UP_MAX)
        } else {
            let fin = answer.get_child("fin", moqui_xmpp::ns::MAM);
            let complete = fin.is_none_or(|fin| attr(fin, "complete") == "true");
            if complete {
                return self.done();
            }
            let last = fin
                .and_then(|fin| fin.get_child("set", moqui_xmpp::ns::RSM))
                .and_then(|set| set.get_child("last", moqui_xmpp::ns::RSM))
                .map(Element::text)
                .or_else(|| cursor.map(str::to_string));
            let Some(last) = last else { return self.done() };
            let query = client::mam_query(Some(&last), None, CATCH_UP_MAX);
            if self.pages >= CATCH_UP_PAGES {
                return self.pause(query);
            }
            self.pages += 1;
            query
        };
        Some(self.ask(query))
    }

    fn ask(&mut self, (iq, query_id): (Element, String)) -> Element {
        self.iq = attr(&iq, "id");
        self.query = query_id;
        iq
    }

    /// Go on with `query` after a pause.
    fn pause(&mut self, (iq, query_id): (Element, String)) -> Option<Element> {
        self.iq.clear();
        self.again = Some((Instant::now() + CATCH_UP_PAUSE, iq, query_id));
        None
    }

    /// The query to go on with, once the pause is over at `now`.
    fn resume(&mut self, now: Instant) -> Option<Element> {
        let (_, iq, query_id) = self.again.take_if(|(at, ..)| now >= *at)?;
        self.pages = 1;
        Some(self.ask((iq, query_id)))
    }

    fn done(&mut self) -> Option<Element> {
        self.iq.clear();
        None
    }
}

/// Run `work` in a context of the server, authorization off; `None` when it is stopping.
fn with_context<T>(weak: &Weak<ExecutionContextFactory>, work: impl FnOnce(&EntityFacade) -> T) -> Option<T> {
    let factory = weak.upgrade()?;
    let facade = factory.entity()?;
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    Some(work(&facade))
}

/// When the status of bridge `bridge` last changed.
fn status_date(facade: &EntityFacade, bridge: &BridgeInfo) -> Option<jiff::Timestamp> {
    let row = facade.find("moqui.chat.ChatBridge").and_then(|find| {
        find.eq("chatBridgeId", Value::string(&bridge.chat_bridge_id))
            .disable_authz()
            .one()
    });
    match row {
        Ok(row) => row
            .and_then(|row| row.get("lastStatusDate").and_then(moqui_core::user::value_millis))
            .and_then(|millis| jiff::Timestamp::from_millisecond(millis).ok()),
        Err(error) => {
            tracing::warn!(
                "JMP client bridge {}: when its status changed was not read: {error}",
                bridge.chat_bridge_id
            );
            None
        }
    }
}

/// The last archive id taken, kept on the bot room's mapping (`JmpServices.ensure#BotRoom`).
fn sync_cursor(bridge: &BridgeInfo) -> Option<String> {
    match crate::call(
        "org.moqui.chat.JmpServices.ensure#BotRoom",
        std::collections::BTreeMap::from([("chatBridgeId".to_string(), Value::string(&bridge.chat_bridge_id))]),
    ) {
        Ok(out) => out
            .get("syncCursor")
            .map(to_plain_string)
            .filter(|cursor| !cursor.is_empty()),
        Err(error) => {
            tracing::warn!(
                "JMP client bridge {}: the catch-up's cursor was not read: {error}",
                bridge.chat_bridge_id
            );
            None
        }
    }
}

/// Keep the last archive id taken (`JmpServices.store#SyncCursor`); a failure is logged.
fn store_sync_cursor(bridge: &BridgeInfo, cursor: &str) {
    if let Err(error) = crate::call(
        "org.moqui.chat.JmpServices.store#SyncCursor",
        std::collections::BTreeMap::from([
            ("chatBridgeId".to_string(), Value::string(&bridge.chat_bridge_id)),
            ("syncCursor".to_string(), Value::string(cursor)),
        ]),
    ) {
        tracing::warn!(
            "JMP client bridge {}: the catch-up's cursor was not kept: {error}",
            bridge.chat_bridge_id
        );
    }
}

/// Connect to `place`: public addresses only unless `allow_internal`.
async fn connect(place: &Place, allow_internal: bool) -> Result<tokio::net::TcpStream, String> {
    let addresses: Vec<std::net::SocketAddr> = tokio::net::lookup_host((place.host.as_str(), place.port))
        .await
        .map_err(|err| format!("{}: {err}", place.host))?
        .filter(|address| allow_internal || !moqui_lib::net::internal_address(address.ip()))
        .collect();
    let mut last = format!("{} has no address to connect to", place.host);
    for address in addresses {
        match tokio::time::timeout(Duration::from_secs(10), tokio::net::TcpStream::connect(address)).await {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Ok(Err(err)) => last = format!("{address}: {err}"),
            Err(_) => last = format!("{address}: no answer in time"),
        }
    }
    Err(last)
}

/// A call's stanza on the session of bridge `bridge_id` (a Jingle iq, or a JMI message, direct or in a `received`
/// carbon of the account `login_jid`): from the account's gateway, handed to this process's SIP engine for the bridge's number. `None` when it is no
/// call's; `Some` with an error to send for an iq no engine took, or one not from the gateway.
pub(crate) fn jingle_of(
    bridge_id: &str,
    login_jid: &str,
    account: &Account,
    stanza: &Element,
) -> Option<Option<Element>> {
    use moqui_xmpp::jingle::is_jingle;
    let call = if is_jingle(stanza) {
        stanza.clone()
    } else if stanza.name() == "message" {
        match client::carbon(stanza, login_jid) {
            Some(("received", inner)) if is_jingle(&inner) => inner,
            // what the person's other apps sent of a call is theirs
            Some((_, inner)) if is_jingle(&inner) => return Some(None),
            _ => return None,
        }
    } else {
        return None;
    };
    let iq = call.name() == "iq";
    if iq && attr(&call, "type") != "set" {
        return None;
    }
    let refuse = || iq.then(|| moqui_xmpp::session::xml::stanza_error(&call, "cancel", "service-unavailable", None));
    let from = attr(&call, "from");
    let domain = from
        .split('/')
        .next()
        .and_then(|bare| bare.rsplit('@').next())
        .unwrap_or("")
        .to_lowercase();
    if domain != account.gateway {
        return Some(refuse());
    }
    let to_engine = moqui_core::comms::JingleFrom::Bridge {
        bridge_id: bridge_id.to_string(),
        number: account.number.clone(),
        domain,
    };
    if moqui_core::comms::jingle_to_engine(&to_engine, &String::from(&call)) {
        Some(None)
    } else {
        Some(refuse())
    }
}

/// What a stanza of the account's stream gave: an answer to send (a ping's), and the archive id of a message taken, with
/// whether the archive gave it.
#[derive(Default)]
struct Taken {
    answer: Option<Element>,
    cursor: Option<String>,
    archived: bool,
}

/// What a stanza of the account's stream is: a message to take (with its archive id) or nothing of the bridge's.
pub(crate) enum Read {
    Message(Box<Stanza>, Option<String>),
    Ping,
    Other,
}

/// Read a stanza of the account `login_jid`'s stream (bound to `bound`): a message of the gateway (direct, a `received`
/// carbon, or archived by query `query_id`) as the `sms-jmp` adapter takes one; a `sent` carbon, or an archived message
/// the account sent from another app, as the owner's (`owner_echo`); a server's ping. The account's own messages from
/// this session (an archived copy) are nothing.
pub(crate) fn read(login_jid: &str, bound: &str, stanza: &Element, query_id: &str) -> Read {
    if stanza.name() == "iq" {
        if attr(stanza, "type") == "get" && stanza.has_child("ping", moqui_xmpp::ns::PING) {
            return Read::Ping;
        }
        return Read::Other;
    }
    if stanza.name() != "message" {
        return Read::Other;
    }
    let live_id = || client::stanza_id(stanza, login_jid);
    let archived = (!query_id.is_empty())
        .then(|| client::mam_result(stanza, query_id, login_jid))
        .flatten();
    let (message, archive_id, sent) = if let Some((archived, id)) = archived {
        let from = attr(&archived, "from");
        let mine = from
            .split('/')
            .next()
            .is_some_and(|bare| bare.eq_ignore_ascii_case(login_jid));
        if mine && from.eq_ignore_ascii_case(bound) {
            // what this session sent: its delivery has it
            return Read::Other;
        }
        (archived, Some(id).filter(|id| !id.is_empty()), mine)
    } else if let Some((kind, inner)) = client::carbon(stanza, login_jid) {
        let id = client::stanza_id(&inner, login_jid).or_else(live_id);
        (inner, id, kind == "sent")
    } else {
        (stanza.clone(), live_id(), false)
    };
    // when it was sent, by the archive
    let origin_millis = client::mam_stamp(stanza, query_id, login_jid)
        .and_then(|stamp| stamp.parse::<jiff::Timestamp>().ok())
        .map(jiff::Timestamp::as_millisecond);
    let parsed = if sent {
        // the outside number's (or the gateway's) JID it went to stands as its from
        if attr(&message, "type") == "error" {
            return Read::Other;
        }
        let to = attr(&message, "to");
        let domain = to
            .split('/')
            .next()
            .and_then(|bare| bare.rsplit('@').next())
            .unwrap_or("")
            .to_lowercase();
        stanza_of(&message).map(|mut parsed| {
            parsed.from = to;
            parsed.domain = domain;
            parsed.owner_echo = true;
            parsed
        })
    } else {
        stanza_of(&message)
    };
    match parsed {
        Some(parsed) if parsed.owner_echo && parsed.body.is_empty() && parsed.links.is_empty() => Read::Other,
        Some(mut parsed) => {
            parsed.origin_millis = origin_millis;
            // one with no id of its own is the same message live and from the archive by its archive id
            if parsed.id.is_empty() {
                parsed.id = archive_id.clone().unwrap_or_default();
            }
            Read::Message(Box::new(parsed), archive_id)
        }
        None => Read::Other,
    }
}

/// Take a stanza of the account's stream (see [`read`]); a server's ping answered.
fn take(
    weak: &Weak<ExecutionContextFactory>,
    bridge: &BridgeInfo,
    login: &Login,
    bound: &str,
    stanza: &Element,
    query_id: &str,
) -> Taken {
    match read(&login.jid, bound, stanza, query_id) {
        Read::Ping => Taken {
            answer: Some(moqui_xmpp::session::xml::iq_result(stanza).build()),
            ..Taken::default()
        },
        Read::Other => Taken::default(),
        Read::Message(parsed, archive_id) => {
            let taken = with_context(weak, |facade| jmp::take(facade, bridge, &login.account, &parsed));
            match taken {
                Some(Ok(_)) => {}
                Some(Err(error)) => tracing::error!(
                    "JMP client bridge {}: a message was not taken: {error}",
                    bridge.chat_bridge_id
                ),
                // the server is stopping: the archive has it for the next catch-up
                None => return Taken::default(),
            }
            Taken {
                answer: None,
                cursor: archive_id,
                archived: parsed.origin_millis.is_some() || stanza.has_child("result", moqui_xmpp::ns::MAM),
            }
        }
    }
}

/// The links of the files of `request`, each uploaded through the account's HTTP upload service (XEP-0363) on the
/// session of bridge `bridge_id`.
fn upload_all(bridge_id: &str, login: &Login, request: &DeliveryRequest) -> Result<Vec<String>, String> {
    let link = link(bridge_id).ok_or_else(|| "the account's session is not connected on this node".to_string())?;
    let factory = moqui_core::context::ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| "no context to read the files in".to_string())?;
    let (service, max) = upload_service(&link, login)?;
    let mut links = Vec::new();
    for file in &request.attachments {
        let media = moqui_core::service::chat_bridge::delivery_file(&factory, bridge_id, &file.chat_attachment_id)
            .ok_or_else(|| "a file of the message could not be read".to_string())?;
        let size = u64::try_from(media.bytes.len()).unwrap_or(u64::MAX);
        if max > 0 && size > max {
            return Err(format!("a file is over the account's upload limit of {max} bytes"));
        }
        let name: String = media
            .file_name
            .chars()
            .filter(|c| !c.is_control() && !matches!(c, '/' | '\\'))
            .take(128)
            .collect();
        let name = if name.trim().is_empty() {
            "file".to_string()
        } else {
            name
        };
        let id = moqui_xmpp::session::xml::random_id();
        let answer = link.request(
            client::upload_request(&id, &service, &name, size, &media.content_type),
            UPLOAD_WAIT,
        )?;
        let slot = client::slot_of(&answer).ok_or_else(|| "the account's upload service gave no slot".to_string())?;
        let mut headers = slot.headers.clone();
        if !media.content_type.is_empty() {
            headers.push(("Content-Type".to_string(), media.content_type.clone()));
        }
        let response = moqui_lib::http::RestClient::new()
            .connect_timeout(Duration::from_secs(10))
            .deny_internal_addresses(!login.allow_internal)
            .https_only(true)
            .open(moqui_lib::http::OpenRequest {
                method: moqui_lib::http::Method::Put,
                url: slot.put.clone(),
                headers,
                body: Some(media.bytes.into()),
                timeout: Some(UPLOAD_PUT),
            })
            .map_err(|error| format!("the upload: {}", error.message()))?;
        if !(200..300).contains(&response.status) {
            return Err(format!("the upload answered {}", response.status));
        }
        links.push(slot.get);
    }
    Ok(links)
}

/// The account's upload service and its largest file, found once a session (its server's disco items).
fn upload_service(link: &Link, login: &Login) -> Result<(String, u64), String> {
    if let Some(found) = lock(&link.upload).clone() {
        return Ok(found);
    }
    let domain = login.jid.rsplit('@').next().unwrap_or("").to_string();
    let items = link.request(
        client::disco_items(&moqui_xmpp::session::xml::random_id(), &domain),
        UPLOAD_WAIT,
    )?;
    let mut candidates = client::items_of(&items);
    candidates.insert(0, domain);
    // a service that does not answer holds up the search a little, and does not end it
    let until = Instant::now() + UPLOAD_WAIT * 2;
    for candidate in candidates.into_iter().take(20) {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let query = client::disco_info(&moqui_xmpp::session::xml::random_id(), &candidate);
        let Ok(info) = link.request(query, left.min(SERVICE_WAIT)) else {
            continue;
        };
        if let Some(max) = client::upload_service(&info) {
            *lock(&link.upload) = Some((candidate.clone(), max));
            return Ok((candidate, max));
        }
    }
    Err("the account's server has no file upload (XEP-0363)".to_string())
}

/// A gateway message's parts, as `receive#JmpStanza` takes them.
pub(crate) fn stanza_of(message: &Element) -> Option<Stanza> {
    let from = attr(message, "from");
    let domain = from.split('/').next()?.rsplit('@').next()?.to_lowercase();
    let body = message
        .get_child("body", moqui_xmpp::ns::CLIENT)
        .map(Element::text)
        .unwrap_or_default();
    let links = message
        .children()
        .filter(|child| child.is("x", moqui_xmpp::ns::OOB))
        .filter_map(|oob| oob.get_child("url", moqui_xmpp::ns::OOB).map(Element::text))
        .take(10)
        .collect();
    let receipt = message
        .get_child("received", moqui_xmpp::ns::RECEIPTS)
        .map(|received| attr(received, "id"))
        .unwrap_or_default();
    let addresses = message
        .get_child("addresses", moqui_xmpp::ns::ADDRESSES)
        .map(|list| {
            list.children()
                .map(|address| attr(address, "jid"))
                .filter(|jid| !jid.is_empty())
                .take(20)
                .collect()
        })
        .unwrap_or_default();
    let error = message
        .get_child("error", moqui_xmpp::ns::CLIENT)
        .and_then(|error| error.children().find(|child| child.ns() == moqui_xmpp::ns::STANZAS))
        .map(|condition| condition.name().to_string())
        .unwrap_or_default();
    Some(Stanza {
        domain,
        from,
        kind: attr(message, "type"),
        id: attr(message, "id"),
        body,
        links,
        receipt,
        addresses,
        error,
        owner_echo: false,
        origin_millis: None,
    })
}

/// Keep the bridge's status; while `dropped_at` is known, as of then: a restart catches up from there.
fn note_status(
    weak: &Weak<ExecutionContextFactory>,
    bridge: &BridgeInfo,
    connected: bool,
    error: Option<&str>,
    dropped_at: Option<jiff::Timestamp>,
) {
    let Some(factory) = weak.upgrade() else { return };
    let Some(facade) = factory.entity() else { return };
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let as_of = dropped_at.map(jiff::Timestamp::as_millisecond);
    moqui_core::service::chat_bridge::note_status_as_of(&facade, &bridge.chat_bridge_id, connected, error, as_of);
}

/// The catch-up has an id to go on after, or is done: the bridge is connected as of now.
fn note_caught_up(weak: &Weak<ExecutionContextFactory>, bridge: &BridgeInfo) {
    let written = with_context(weak, |facade| {
        facade
            .find("moqui.chat.ChatBridge")?
            .eq("chatBridgeId", Value::string(&bridge.chat_bridge_id))
            .eq("statusId", Value::string("CbsConnected"))
            .disable_authz()
            .update_all([("lastStatusDate".to_string(), moqui_core::user::now_value())])
    });
    if let Some(Err(error)) = written {
        tracing::warn!(
            "JMP client bridge {}: since when it is connected was not written: {error}",
            bridge.chat_bridge_id
        );
    }
}

/// SRV lookups by the system's resolver (hickory with the system's configuration), built for the session's runtime.
#[derive(Default)]
struct SystemResolver {
    resolver: std::sync::OnceLock<Option<hickory_resolver::TokioResolver>>,
}

impl moqui_xmpp::s2s::resolve::Resolver for SystemResolver {
    fn srv<'a>(
        &'a self,
        name: &'a str,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Vec<moqui_xmpp::s2s::resolve::Srv>, String>> + Send + 'a>,
    > {
        Box::pin(async move {
            let resolver = self.resolver.get_or_init(|| {
                hickory_resolver::TokioResolver::builder_tokio()
                    .and_then(|mut builder| {
                        builder.options_mut().timeout = Duration::from_secs(5);
                        builder.build()
                    })
                    .ok()
            });
            let Some(resolver) = resolver else {
                return Ok(Vec::new());
            };
            let key = hickory_resolver::proto::rr::Name::from_str_relaxed(name)
                .map_err(|err| format!("{name} is not a DNS name: {err}"))?;
            match resolver.srv_lookup(key).await {
                Ok(lookup) => Ok(lookup
                    .answers()
                    .iter()
                    .filter_map(|record| match &record.data {
                        hickory_resolver::proto::rr::RData::SRV(srv) => Some(moqui_xmpp::s2s::resolve::Srv {
                            priority: srv.priority,
                            weight: srv.weight,
                            port: srv.port,
                            target: srv.target.to_ascii().trim_end_matches('.').to_ascii_lowercase(),
                        }),
                        _ => None,
                    })
                    .collect()),
                Err(err) if err.is_no_records_found() => Ok(Vec::new()),
                Err(err) => Err(format!("the SRV records of {name}: {err}")),
            }
        })
    }
}

#[cfg(test)]
#[path = "jmp_client_tests.rs"]
mod tests;
