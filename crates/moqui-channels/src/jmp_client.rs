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
//!   test) and `allowInternalAddresses` (a test's).
//! - **One connection a bridge in a cluster**: the node holding its lease (`EdgeSenderLock` `jmp-client:<bridge>`,
//!   [`crate::lease`]; at most `chat@jmp-client-node-max` a node) runs its session on a thread of its own. A send on
//!   another node is tried again until it reaches the holder's queue (not connected there).
//! - **In**: messages from the gateway, and `received` carbons of them (one the person's other apps were sent), as the
//!   `sms-jmp` adapter takes them; a server ping is answered. **Catch-up**: after a reconnect the account's archive
//!   (XEP-0313) since the stream dropped. `sent` carbons (a text from the person's own phone) are not stored yet.
//! - **Out**: the `sms-jmp` adapter's message, from the bound JID.

use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_core::service::chat_bridge::{
    BridgeInfo, Capabilities, ChatBridgeAdapter, DeliveryOutcome, DeliveryRequest, FetchedMedia,
};
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::lock;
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
/// How many archived messages a catch-up reads at most.
const CATCH_UP_MAX: u32 = 200;

/// A running session's handle: its outbox and its stop.
struct Running {
    outbox: mpsc::UnboundedSender<Element>,
    stop: Arc<AtomicBool>,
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
            allow_internal: bridge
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
            .map(|running| running.outbox.clone());
        jmp::deliver_from(bridge, request, &login.account, &login.jid, |stanzas, id| {
            let Some(outbox) = &outbox else {
                return DeliveryOutcome::Retry {
                    error: "the account's session does not run on this node".to_string(),
                    not_connected: true,
                };
            };
            for stanza in stanzas {
                let Ok(element) = stanza.parse::<Element>() else {
                    return DeliveryOutcome::Failed {
                        reason_code: "bridgeUnsupported".to_string(),
                        error: "a stanza that is not well formed".to_string(),
                    };
                };
                if outbox.send(element).is_err() {
                    return DeliveryOutcome::Retry {
                        error: "the account's session stopped".to_string(),
                        not_connected: true,
                    };
                }
            }
            DeliveryOutcome::Accepted {
                remote_event_id: id.to_string(),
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
            let (mut guard, _) = self
                .signal
                .wait_timeout_while(guard, PASS_EVERY, |woken| !*woken && !self.stop.load(Ordering::SeqCst))
                .unwrap_or_else(std::sync::PoisonError::into_inner);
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
        // sessions this node no longer holds (or whose thread ended) stop
        sessions.retain(|bridge, running| {
            let keep = held.contains(bridge) && running.thread.as_ref().is_some_and(|thread| !thread.is_finished());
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

/// The client bridges not disabled.
fn client_bridges(facade: &EntityFacade) -> Result<Vec<BridgeInfo>, moqui_lib::error::Error> {
    let rows = facade
        .find("moqui.chat.ChatBridge")?
        .eq("adapterName", Value::string(ADAPTER))
        .disable_authz()
        .list()?;
    let mut bridges = Vec::new();
    for row in rows.values() {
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
    let stopping = Arc::clone(&stop);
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
            runtime.block_on(session_loop(bridge, login, inbox, stopping, weak));
        })
        .map_err(|error| format!("its session's thread did not start: {error}"))?;
    Ok(Running {
        outbox,
        stop,
        thread: Some(thread),
    })
}

/// Keep the account's session up until stopped: connect, sign in, catch up, then stanzas both ways.
async fn session_loop(
    bridge: BridgeInfo,
    login: Login,
    mut inbox: mpsc::UnboundedReceiver<Element>,
    stop: Arc<AtomicBool>,
    weak: Weak<ExecutionContextFactory>,
) {
    let mut failures = 0usize;
    let mut dropped_at: Option<jiff::Timestamp> = None;
    while !stop.load(Ordering::SeqCst) {
        match run_once(&bridge, &login, &mut inbox, &stop, &weak, dropped_at).await {
            Ok(()) => failures = 0,
            Err(error) => {
                tracing::warn!("JMP client bridge {}: {error}", bridge.chat_bridge_id);
                note_status(&weak, &bridge, false, Some(&error.to_string()));
                failures += 1;
            }
        }
        dropped_at = Some(jiff::Timestamp::now());
        let wait = BACKOFF[failures.min(BACKOFF.len() - 1)];
        let until = Instant::now() + Duration::from_secs(wait);
        while Instant::now() < until && !stop.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}

/// One session: until it drops (an error) or is stopped (`Ok`).
async fn run_once(
    bridge: &BridgeInfo,
    login: &Login,
    inbox: &mut mpsc::UnboundedReceiver<Element>,
    stop: &AtomicBool,
    weak: &Weak<ExecutionContextFactory>,
    since: Option<jiff::Timestamp>,
) -> Result<(), ClientError> {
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
            Ok(stream) => match client::sign_in(stream, place, &config).await {
                Ok(signed_in) => {
                    session = Some(signed_in);
                    break;
                }
                Err(error @ ClientError::Auth(_)) => return Err(error),
                Err(error) => last = error,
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
    note_status(weak, bridge, true, None);
    let (mut reader, mut writer) = (session.reader, session.writer);
    // what came while the stream was down, from the account's archive
    let mut catching_up = None;
    if let Some(since) = since {
        let (query, query_id) = client::mam_query(None, Some(&since.to_string()), CATCH_UP_MAX);
        writer.send(&query).await?;
        catching_up = Some(query_id);
    }
    loop {
        if stop.load(Ordering::SeqCst) {
            writer.close().await;
            return Ok(());
        }
        tokio::select! {
            stanza = reader.next() => {
                let stanza = stanza?;
                if let Some(answer) = take(weak, bridge, &login.account, &stanza, catching_up.as_deref()) {
                    writer.send(&answer).await?;
                }
            }
            out = inbox.recv() => {
                let Some(out) = out else { return Ok(()) };
                writer.send(&out).await?;
            }
            () = tokio::time::sleep(Duration::from_millis(500)) => {}
        }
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

/// A stanza from the account's stream: a message of the gateway (direct, a `received` carbon, or archived) taken as
/// the `sms-jmp` adapter takes one; a server's ping answered (the answer returned).
fn take(
    weak: &Weak<ExecutionContextFactory>,
    bridge: &BridgeInfo,
    account: &Account,
    stanza: &Element,
    query_id: Option<&str>,
) -> Option<Element> {
    if stanza.name() == "iq" {
        if attr(stanza, "type") == "get" && stanza.has_child("ping", moqui_xmpp::ns::PING) {
            return Some(moqui_xmpp::session::xml::iq_result(stanza).build());
        }
        return None;
    }
    if stanza.name() != "message" {
        return None;
    }
    let message = if let Some((archived, _)) = query_id.and_then(|query| client::mam_result(stanza, query)) {
        archived
    } else if let Some((kind, inner)) = client::carbon(stanza) {
        if kind != "received" {
            return None;
        }
        inner
    } else {
        stanza.clone()
    };
    let parsed = stanza_of(&message)?;
    let factory = weak.upgrade()?;
    let facade = factory.entity()?;
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    if let Err(error) = jmp::take(&facade, bridge, account, &parsed) {
        tracing::error!(
            "JMP client bridge {}: a message was not taken: {error}",
            bridge.chat_bridge_id
        );
    }
    None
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
    Some(Stanza {
        domain,
        from,
        kind: attr(message, "type"),
        id: attr(message, "id"),
        body,
        links,
        receipt,
        addresses,
    })
}

fn note_status(weak: &Weak<ExecutionContextFactory>, bridge: &BridgeInfo, connected: bool, error: Option<&str>) {
    let Some(factory) = weak.upgrade() else { return };
    let Some(facade) = factory.entity() else { return };
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    moqui_core::service::chat_bridge::note_status(&facade, &bridge.chat_bridge_id, connected, error);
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
