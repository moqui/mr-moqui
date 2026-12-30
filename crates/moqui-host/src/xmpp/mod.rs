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

//! XMPP for local users (plans/archive/Comms-Framework.md §4.3, C3a; docs/interfaces/XMPP.md): the host's side of
//! [`moqui_xmpp`]. The listener registry starts and stops it while the server runs (`listeners/xmpp.rs`,
//! plans/archive/Runtime-Config.md RC8): on while `xmpp-server@enabled` is true, for `xmpp-server@domain`; on with no domain it is
//! Failed, naming it. Each start is a node ([`XmppNode`]): its own runtime, its [`Server`] with its sessions, and its
//! client ports. What a node is started for ([`XmppBind`]: the domain, the rooms' and uploads' domains and the client
//! ports) is fixed for its life, so a change of any of it stops the node and starts another, whose sessions are new; the
//! rest ([`XmppLive`]) applies to the sessions that start after it.
//!
//! - **Listeners.** `xmpp-server@port` (STARTTLS, 5222) on `xmpp-server@host` and `xmpp-server@tls-port` (direct TLS, ALPN
//!   `xmpp-client`, 5223) on `xmpp-server@tls-host`, an empty one leaving that client port off, on the node's runtime;
//!   each opens on its own: one that is not a port is left closed and named, and one that does not bind is named on the
//!   row and opened by a later pass. The certificates come
//!   from `runtime/cert` by the name the client asks for ([`crate::tls::CertStore`]: the domain, `rooms.` and `upload.`,
//!   else `default`). At most [`PER_SOURCE`] connections from one source at once (an IPv6 /64 is one, an IPv4-mapped
//!   address is its IPv4 one, [`moqui_lib::source_guard::source_key`]) and [`MAX_CONNECTIONS`] in all, WebSockets
//!   included. `/xmpp-websocket` (RFC 7395) on the web listeners while `xmpp-server@websocket-enabled` is on ([`ws`],
//!   read on each request), and `/xmpp-upload/` for files ([`upload`]): mounted whatever the switches, they answer 404
//!   while no node runs.
//! - **Stop.** A node's stop takes no new connection and lets its client ports go at once, the routes and an edge
//!   node's tunnels no longer reach it, and its sessions (over TCP, direct TLS, WebSocket and tunnels) are told
//!   `system-shutdown` after the registry's grace, or at once with "end connections now" and at the process stop
//!   ([`Server::stop_sessions`]); a TLS handshake, an all-in-one node's domain sniff and a connection piped to a paired
//!   node end with them. The failed sign-ins are counted across nodes ([`XmppSlot`]).
//! - **Federation** (C3b, plans/archive/JMP-Chat.md §4.2) while `xmpp-server@s2s-enabled` is true ([`s2s`]): the node's server
//!   sends stanzas for other servers through its [`s2s::Federation`], which takes other servers' streams on
//!   `xmpp-server@s2s-port`; part of what the node is started for, so a change of an s2s setting starts it again.
//! - **Settings.** External services (XEP-0215) hand out TURN credentials only with `xmpp-server@turn-enabled`; the SCRAM salts
//!   of unknown users derive from `xmpp-server@scram-decoy-key` (generated when unset), so they stay the same across restarts.
//! - **The backend.** Each service the session names runs on a request worker ([`crate::worker`]): as the signed-in
//!   user, logged in by username (`internal_login_scoped`, which refuses a disabled account, with the scope of the app
//!   password every session signs in by), or as internal work.
//! - **Pushes.** A subscription to the notification bus's `notification-message` topic, as `/notws` has, hands every
//!   chat push to the session registry, which keeps the ones for its users.
//! - **Behind an edge node** (plans/archive/Edge-Node.md §5.4, E9). An edge node starts no XMPP server of its own; its tunnel
//!   ports (`edge@xmpp-port`, `edge@xmpp-tls-port`) pipe each client down the link, and [`serve_tunneled`] serves the
//!   stream here as a connection from the client the edge node names, with this node's certificates and TLS, so
//!   channel binding keeps its exporter. This node needs no listener of its own for that.
//! - **On an all-in-one node** (plans/archive/Edge-Node2.md §4.1, E16) its own client ports serve its pairings' domains too:
//!   a connection that names a paired node's XMPP domain (the TLS server name, the stream header's `to`) goes down
//!   that node's link (`edge_link::tunnel::xmpp_to_pairing`), and the rest are served here, so one pair of ports
//!   takes every domain.

pub(crate) mod blocks;
#[cfg(feature = "edge")]
pub(crate) mod edge_s2s;
pub(crate) mod s2s;
pub(crate) mod upload;
pub(crate) mod wire;
pub(crate) mod ws;

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use moqui_core::context::conf_env::switch_on;
use moqui_core::context::{Error as CoreError, ExecutionContext, ExecutionContextFactory};
use moqui_core::notify::NOTIFICATION_MESSAGE;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use moqui_xmpp::backend::{Backend, BoxFuture, CallError, Caller};
use moqui_xmpp::{Config, Server};
use serde_json::Value as Json;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_rustls::TlsAcceptor;

use crate::held::{Held, HeldGuard};
use crate::port_check::{Proto, Target};

/// Connections from one source (an IPv4 address, an IPv6 /64) at once.
const PER_SOURCE: usize = 20;
/// Connections at once in all (TCP and WebSocket).
const MAX_CONNECTIONS: usize = 10_000;

/// Open connections by source, against [`PER_SOURCE`] and [`MAX_CONNECTIONS`].
type Sources = moqui_lib::source_guard::SourceSlots;

/// The startup report's name for the XMPP client listeners.
pub(crate) const LISTENER: &str = "XMPP";

/// The client ports: the port setting, the host setting, and whether the port is direct TLS (else STARTTLS).
pub(crate) const CLIENT_PORTS: [(&str, &str, bool); 2] = [
    ("xmpp-server@port", "xmpp-server@host", false),
    ("xmpp-server@tls-port", "xmpp-server@tls-host", true),
];

/// The webroot webapp's public HTTPS port, the upload URLs' port while `xmpp-server/upload@url` is empty.
const HTTPS_PORT: &str = "webapp-list/webapp[webroot]@https-port";

/// How long a client port's bind may take before it is given up.
const BIND_LIMIT: Duration = Duration::from_secs(30);

/// The XMPP server of this process as the HTTP routes, the edge link's tunnels and the tests reach it.
pub struct XmppSlot {
    /// The node that serves now, as its start left it; none while none runs.
    serving: Mutex<Option<Serving>>,
    /// The open connections by source, TCP, WebSocket and tunneled, whatever node took them.
    sources: Sources,
    /// The failed sign-ins by source, whatever node counted them: each node's server shares it, so a new start (another
    /// domain, port or host, or a bind kept after a new one failed) blocks the sources the last one blocked.
    guard: moqui_xmpp::SignInGuard,
}

impl Default for XmppSlot {
    fn default() -> Self {
        XmppSlot {
            serving: Mutex::default(),
            sources: Sources::new(MAX_CONNECTIONS, PER_SOURCE),
            guard: Server::new_guard(),
        }
    }
}

/// A server of `factory`'s XMPP server for `config`, its sessions' service calls on the request workers, counting
/// failed sign-ins in the guard every node of the factory shares ([`XmppSlot`]).
/// Its stanzas for other servers leave through `outbound` (federation), else none leaves.
fn new_server(
    factory: &Arc<ExecutionContextFactory>,
    config: Config,
    outbound: Option<Box<dyn moqui_xmpp::Outbound>>,
) -> Arc<Server> {
    let backend: Arc<dyn Backend> = Arc::new(HostBackend {
        factory: Arc::downgrade(factory),
    });
    let guard = factory.extension(|_| XmppSlot::default()).guard.clone();
    match outbound {
        Some(outbound) => Server::with_outbound_and_guard(config, backend, outbound, guard),
        None => Server::sharing_guard(config, backend, guard),
    }
}

/// What the routes and the tunnels reach the node that serves now by.
#[derive(Clone)]
pub(crate) struct Serving {
    /// Its node's number, so an older node's stop leaves a newer one's place alone.
    node: u64,
    pub(crate) server: Arc<Server>,
    /// What a stream tunneled from an edge node is served with.
    intake: Intake,
    /// What the node's stop waits for: a session over a WebSocket or a tunnel is counted there too.
    pub(crate) held: Arc<Held>,
    /// The STARTTLS and direct TLS client ports' addresses, each while its loop runs.
    addresses: (Option<SocketAddr>, Option<SocketAddr>),
    /// The s2s port's address while its loop runs.
    s2s: Option<SocketAddr>,
}

/// The TLS settings of both kinds of client connection and the node's runtime, so a tunneled stream is served as a
/// listener's connection would be. Each kind's TLS is made when first needed, by a client port or by the first tunnel,
/// so a node that serves only the WebSocket never reads `runtime/cert` for it.
#[derive(Clone)]
#[cfg_attr(not(feature = "edge"), allow(dead_code))]
struct Intake {
    runtime_dir: Arc<std::path::Path>,
    starttls: Arc<std::sync::OnceLock<Option<TlsAcceptor>>>,
    direct: Arc<std::sync::OnceLock<Option<TlsAcceptor>>>,
    runtime: tokio::runtime::Handle,
}

impl Intake {
    /// The TLS of `direct` or STARTTLS connections, made the first time; None, logged once, when it cannot be.
    fn acceptor(&self, direct: bool) -> Option<TlsAcceptor> {
        let cell = if direct { &self.direct } else { &self.starttls };
        cell.get_or_init(|| match tls_acceptor(&self.runtime_dir, direct) {
            Ok(acceptor) => Some(acceptor),
            Err(err) => {
                let kind = if direct { "direct TLS" } else { "STARTTLS" };
                tracing::error!(
                    "XMPP: {kind} connections are off, on this node's port and through an edge node: {err}"
                );
                None
            }
        })
        .clone()
    }
}

/// A connection counted against its source and the total; dropping it gives the place back.
pub(crate) type Admitted = moqui_lib::source_guard::SourceSlot;

/// A place for a connection from `ip`; None when its source (an IPv6 /64) has [`PER_SOURCE`] open or the server
/// [`MAX_CONNECTIONS`].
fn admit(sources: &Sources, ip: IpAddr) -> Option<Admitted> {
    sources.take(ip).ok()
}

/// Whether `ip` is a trusted proxy, a TCP load balancer that stands for all who come through it.
fn is_proxy(factory: &Weak<ExecutionContextFactory>, ip: IpAddr) -> bool {
    let guard = factory.upgrade().and_then(|factory| crate::guard::of(&factory));
    guard.is_some_and(|guard| guard.trusts(ip))
}

/// [`admit`], but for a trusted proxy (`proxied`), which has no limit of one source.
fn admit_from(sources: &Sources, ip: IpAddr, proxied: bool) -> Option<Admitted> {
    if proxied {
        sources.take_proxied(ip).ok()
    } else {
        admit(sources, ip)
    }
}

/// A place for a WebSocket connection from `ip`, counted with the TCP ones.
pub(crate) fn admit_websocket(factory: &ExecutionContextFactory, ip: IpAddr) -> Option<Admitted> {
    admit(&factory.extension(|_| XmppSlot::default()).sources, ip)
}

/// What a node of the XMPP server is started for (plans/archive/Runtime-Config.md §3.1): the domain of its users' addresses,
/// its rooms' and uploads' domains, which its sessions' addresses are made of, and its client ports. A change of any
/// stops the node and starts another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct XmppBind {
    pub(crate) domain: String,
    pub(crate) rooms_domain: String,
    pub(crate) upload_domain: String,
    /// Each client port's host and port, in the order of [`CLIENT_PORTS`]; none while its port is empty.
    pub(crate) ports: [Option<(String, u16)>; 2],
    /// Federation's settings while `xmpp-server@s2s-enabled` is true.
    pub(crate) s2s: Option<s2s::S2sBind>,
}

/// The SCRAM decoy key (`xmpp-server@scram-decoy-key`), kept out of a debug print; empty while it is not set.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct DecoyKey(Vec<u8>);

impl std::fmt::Debug for DecoyKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() {
            "DecoyKey(unset)"
        } else {
            "DecoyKey(set)"
        })
    }
}

/// What a running node takes in place (plans/archive/Runtime-Config.md §3.1): each session that starts after it reads it, and
/// each stanza routed between sessions after it the limits; an open session keeps what it started with.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct XmppLive {
    /// The HTTPS base of upload slots: `xmpp-server/upload@url`, else the domain on the webroot's HTTPS port.
    pub(crate) upload_base_url: String,
    pub(crate) upload_max_bytes: u64,
    pub(crate) resume_timeout: Duration,
    pub(crate) fast_token_lifetime: Duration,
    pub(crate) turn_enabled: bool,
    pub(crate) routed_rate: f64,
    pub(crate) routed_burst: f64,
    pub(crate) decoy_key: DecoyKey,
    /// The settings that are not what they should be, each with its default used: named on the row and logged.
    pub(crate) problems: Vec<String>,
}

/// What the XMPP server runs with by the running conf `setting` reads (by selector, trimmed, empty when unset), its
/// SCRAM decoy key `decoy_key`: what its node is started for and what it takes in place; or, while it is on, what is
/// missing or wrong (plans/archive/Runtime-Config.md §3.2): no domain, or every client port set not a port. One client port
/// that is not a port is left closed and named among the problems, and the other opens (AGENTS.md, failure
/// tolerance).
///
/// # Errors
///
/// Returns why it cannot run: no `xmpp-server@domain`, or each client port that is set not a port.
pub(crate) fn settings(
    setting: &dyn Fn(&str) -> String,
    decoy_key: &str,
    dialback_secret: &str,
) -> Result<(XmppBind, XmppLive), String> {
    let domain = setting(moqui_core::comms::XMPP_DOMAIN).to_lowercase();
    if domain.is_empty() {
        // as the protocol readiness says it (ConfigurationProtocols.js)
        return Err(format!("no {}", moqui_core::comms::XMPP_DOMAIN));
    }
    let named = |selector: &str, default: String| match setting(selector).to_lowercase() {
        text if text.is_empty() => default,
        text => text,
    };
    let mut problems = Vec::new();
    let shared_host = setting("xmpp-server@host");
    let mut ports = [None, None];
    let mut not_ports = Vec::new();
    for (port, (port_name, host_name, _)) in ports.iter_mut().zip(CLIENT_PORTS) {
        let text = setting(port_name);
        if text.is_empty() {
            continue;
        }
        let Ok(number) = text.parse::<u16>() else {
            not_ports.push(format!("{port_name} {text} is not a port"));
            continue;
        };
        let host = [setting(host_name), shared_host.clone()]
            .into_iter()
            .find(|host| !host.is_empty())
            .unwrap_or_else(|| "0.0.0.0".to_string());
        *port = Some((host, number));
    }
    if !not_ports.is_empty() && ports.iter().all(Option::is_none) {
        return Err(not_ports.join("; "));
    }
    problems.extend(
        not_ports
            .into_iter()
            .map(|reason| format!("{reason}; that client port is closed")),
    );
    let defaults = Config::for_domain(&domain);
    let upload_base_url = match setting("xmpp-server/upload@url") {
        base if base.is_empty() => match setting(HTTPS_PORT).as_str() {
            "" | "443" => format!("https://{domain}"),
            port => format!("https://{domain}:{port}"),
        },
        base => base.trim_end_matches('/').to_string(),
    };
    let upload_max_bytes = number(
        setting,
        "xmpp-server/upload@max-bytes",
        defaults.upload_max_bytes,
        &mut problems,
    );
    let resume_seconds = number(setting, "xmpp-server@resume-seconds", 300_u64, &mut problems).min(3600);
    let fast_token_days = number(setting, "xmpp-server@fast-token-days", 14_u64, &mut problems).clamp(1, 365);
    let routed_rate = rate(setting, "xmpp-server@routed-rate", defaults.routed_rate, &mut problems);
    let routed_burst = rate(
        setting,
        "xmpp-server@routed-burst",
        defaults.routed_burst,
        &mut problems,
    );
    let decoy_key = if decoy_key.is_empty() || decoy_key.ends_with("CHANGEME") {
        DecoyKey::default()
    } else {
        DecoyKey(decoy_key.as_bytes().to_vec())
    };
    let s2s = s2s::S2sBind::of(setting, &shared_host, dialback_secret, &mut problems);
    let bind = XmppBind {
        rooms_domain: named("xmpp-server@rooms-domain", defaults.rooms_domain.clone()),
        upload_domain: named("xmpp-server@upload-domain", defaults.upload_domain.clone()),
        domain,
        ports,
        s2s,
    };
    let live = XmppLive {
        upload_base_url,
        upload_max_bytes,
        resume_timeout: Duration::from_secs(resume_seconds),
        fast_token_lifetime: Duration::from_secs(fast_token_days * 86_400),
        turn_enabled: switch_on(&setting("xmpp-server@turn-enabled")),
        routed_rate: routed_rate.clamp(0.01, 10_000.0),
        routed_burst: routed_burst.clamp(1.0, 100_000.0),
        decoy_key,
        problems,
    };
    Ok((bind, live))
}

/// The number `setting` gives `name`, else `default`; one that is not a number is a problem, and its default is used.
fn number<T: std::str::FromStr>(
    setting: &dyn Fn(&str) -> String,
    name: &str,
    default: T,
    problems: &mut Vec<String>,
) -> T {
    let text = setting(name);
    if text.is_empty() {
        return default;
    }
    text.parse().unwrap_or_else(|_| {
        problems.push(format!("{name} {text} is not a number, its default is used"));
        default
    })
}

/// [`number`] of a rate, which must also be finite.
fn rate(setting: &dyn Fn(&str) -> String, name: &str, default: f64, problems: &mut Vec<String>) -> f64 {
    let value = number(setting, name, default, problems);
    if value.is_finite() {
        value
    } else {
        problems.push(format!("{name} {value} is not a number, its default is used"));
        default
    }
}

/// The settings of a node started for `bind` with `live`.
fn config_of(bind: &XmppBind, live: &XmppLive) -> Config {
    let mut config = Config::for_domain(&bind.domain);
    config.rooms_domain.clone_from(&bind.rooms_domain);
    config.upload_domain.clone_from(&bind.upload_domain);
    config.upload_base_url.clone_from(&live.upload_base_url);
    config.upload_max_bytes = live.upload_max_bytes;
    config.resume_timeout = live.resume_timeout;
    config.fast_token_lifetime = live.fast_token_lifetime;
    config.turn_enabled = live.turn_enabled;
    config.routed_rate = live.routed_rate;
    config.routed_burst = live.routed_burst;
    config.decoy_key.clone_from(&live.decoy_key.0);
    config
}

/// The services read these, resolved from the conf (its defaults filled in): the bookmarks' room JIDs, the URLs of
/// files sent to XMPP clients; runtime state, not settings (plans/archive/Conf-Paths.md, Decisions), set by each start
/// and by settings taken in place.
fn resolved(config: &Config) {
    moqui_lib::env::set_property("xmpp_resolved_rooms_domain", config.rooms_domain.clone());
    moqui_lib::env::set_property("xmpp_resolved_upload_url", config.upload_base_url.clone());
    moqui_lib::env::set_property("xmpp_resolved_upload_max_bytes", config.upload_max_bytes.to_string());
}

/// The numbers of nodes, so a stopping node leaves a newer node's place in the slot alone.
static NEXT_NODE: AtomicU64 = AtomicU64::new(1);

/// One start of the XMPP server (plans/archive/Runtime-Config.md §3.1): its own runtime, its server and sessions, its
/// subscription to the chat pushes and its client ports' accept loops, with what counts them. The listener registry holds
/// it in its runs: the run of a start that opened part of its client ports and the run of a later pass that opens the
/// rest share it. Dropped with the last of them, on a plain thread (its runtime's drop blocks), it ends what is left.
pub(crate) struct XmppNode {
    id: u64,
    factory: Weak<ExecutionContextFactory>,
    bind: XmppBind,
    server: Arc<Server>,
    intake: Intake,
    _subscription: moqui_core::notify::Subscription,
    /// Turns true when its client ports take no more connections: their loops end and let the ports go.
    accept: watch::Sender<bool>,
    /// Its accept loops and its sessions over them, over a WebSocket or tunneled.
    held: Arc<Held>,
    /// Each client port's address while its loop runs, in the order of [`CLIENT_PORTS`].
    addresses: Mutex<[Option<SocketAddr>; 2]>,
    /// Its stop has begun: no later start takes it over.
    stopping: AtomicBool,
    /// An all-in-one node's: its client ports take its paired nodes' XMPP domains too (E16).
    routes: bool,
    /// Its federation, while `xmpp-server@s2s-enabled` is true and it started.
    federation: Option<s2s::Federation>,
    /// Why federation did not start, for the row.
    notes: Vec<String>,
    /// Last, so it drops after the rest: its drop ends the tasks still on it.
    runtime: tokio::runtime::Runtime,
}

impl XmppNode {
    /// Start a node of `factory`'s XMPP server for `bind` with `live`: its runtime, its server and its subscription to
    /// the chat pushes. No client port opens here ([`XmppNode::open_missing`]), and nothing reaches it until
    /// [`XmppNode::publish`].
    ///
    /// # Errors
    ///
    /// Returns why when the notification bus refuses its subscription or its runtime does not start.
    pub(crate) fn new(factory: &Arc<ExecutionContextFactory>, bind: &XmppBind, live: &XmppLive) -> Result<Self, Error> {
        let mut config = config_of(bind, live);
        if config.decoy_key.is_empty() {
            tracing::warn!(
                "XMPP: xmpp-server@scram-decoy-key is not set; unknown users' SCRAM salts change with each start"
            );
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("moqui-xmpp")
            .enable_all()
            .build()
            .map_err(|err| Error::new("the XMPP server's runtime did not start").with_source(err))?;
        // federation first, as the server's outbound; one that does not start leaves the server for its local users
        // (failure tolerance), the reason on the row
        let mut notes = Vec::new();
        let all_in_one = moqui_core::edge::settings(factory).all_in_one();
        let federation = bind.s2s.as_ref().and_then(|s2s_bind| {
            let domains = vec![
                bind.domain.clone(),
                bind.rooms_domain.clone(),
                bind.upload_domain.clone(),
            ];
            if s2s_bind.through_edge {
                // the edge node's streams carry it (J4): queued both ways
                return Some(s2s::Federation::through_edge(
                    runtime.handle(),
                    &domains,
                    factory,
                    s2s_bind.allow_internal,
                ));
            }
            let edge = all_in_one.then_some(factory);
            match s2s::Federation::start(runtime.handle(), factory.runtime_dir(), domains, s2s_bind, edge) {
                Ok(federation) => Some(federation),
                Err(err) => {
                    tracing::error!("XMPP: federation did not start, the server serves its own users: {err}");
                    notes.push(format!("federation did not start: {err}"));
                    None
                }
            }
        });
        let outbound = federation.as_ref().map(s2s::Federation::outbound);
        config.federation = federation.is_some();
        let server = new_server(factory, config, outbound);
        if let Some(federation) = &federation {
            blocks::keep(factory, &federation.blocks(), runtime.handle());
            // remote users' stanzas to the server's sessions and services, and the federation bridge's sends
            federation.attach(
                &server,
                Arc::new(HostBackend {
                    factory: Arc::downgrade(factory),
                }),
            );
            moqui_core::service::chat_bridge::register_adapter(factory, federation.adapter());
        }
        let pushed = Arc::downgrade(&server);
        let subscription = moqui_core::notify::subscribe(
            NOTIFICATION_MESSAGE,
            Arc::new(move |message: &moqui_core::notify::TopicMessage| {
                if let Some(server) = pushed.upgrade() {
                    server.registry.deliver_notice(&message.body);
                }
            }),
        )
        .map_err(|err| {
            Error::new(format!(
                "the notification bus refused the XMPP server's subscription: {err}"
            ))
        })?;
        // both kinds' TLS, made for a client port here or for the first stream an edge node tunnels here
        let intake = Intake {
            runtime_dir: Arc::from(factory.runtime_dir()),
            starttls: Arc::default(),
            direct: Arc::default(),
            runtime: runtime.handle().clone(),
        };
        Ok(Self {
            id: NEXT_NODE.fetch_add(1, Ordering::SeqCst),
            factory: Arc::downgrade(factory),
            bind: bind.clone(),
            server,
            intake,
            _subscription: subscription,
            accept: watch::Sender::new(false),
            held: Arc::new(Held::default()),
            addresses: Mutex::new([None, None]),
            stopping: AtomicBool::new(false),
            routes: moqui_core::edge::settings(factory).all_in_one(),
            federation,
            notes,
            runtime,
        })
    }

    /// Whether a start for `bind` takes this node over to open the client ports it lacks: it was started for the same,
    /// and its stop has not begun.
    pub(crate) fn takes_over(&self, bind: &XmppBind) -> bool {
        !self.stopping.load(Ordering::SeqCst) && self.bind == *bind
    }

    /// Open each client port of its bind that does not run, each on its own on this plain thread (failure tolerance):
    /// one that does not open is left for a later pass. Why each that did not open did not, by its setting.
    pub(crate) fn open_missing(&self) -> Vec<String> {
        let mut failed = Vec::new();
        for (index, (port_name, _, direct)) in CLIENT_PORTS.into_iter().enumerate() {
            let Some((host, port)) = &self.bind.ports[index] else {
                continue;
            };
            if lock(&self.addresses)[index].is_some() {
                continue;
            }
            match self.open(port_name, host, *port, direct) {
                Ok(address) => lock(&self.addresses)[index] = Some(address),
                Err(err) => failed.push(format!("{port_name} did not open: {err}")),
            }
        }
        if let Err(err) = self.open_s2s() {
            failed.push(format!("{} did not open: {err}", s2s::PORT));
        }
        failed
    }

    /// Open the s2s port of its federation when it has one set and it does not run.
    fn open_s2s(&self) -> Result<(), String> {
        let (Some(federation), Some(s2s_bind)) = (&self.federation, &self.bind.s2s) else {
            return Ok(());
        };
        let Some(streams) = &federation.s2s else {
            return Ok(());
        };
        let Some((host, port)) = &s2s_bind.listen else {
            return Ok(());
        };
        if federation.address().is_some() {
            return Ok(());
        }
        let target = Target::optional(LISTENER, s2s::PORT, host, *port, Proto::Tcp);
        let address = (host.clone(), *port);
        let listener = crate::edge::on_runtime(self.runtime.handle(), BIND_LIMIT, async move {
            TcpListener::bind(address).await
        })?
        .map_err(|err| crate::port_check::explain(&target, &err))?;
        let local = listener
            .local_addr()
            .map_err(|err| format!("it has no address: {err}"))?;
        let looping = self.held.hold_loop();
        let sources = self.factory.upgrade().map_or_else(
            || Sources::new(MAX_CONNECTIONS, PER_SOURCE),
            |factory| factory.extension(|_| XmppSlot::default()).sources.clone(),
        );
        self.runtime.spawn(s2s::accept_loop(
            listener,
            Arc::clone(streams),
            Weak::clone(&self.factory),
            sources,
            Arc::clone(&self.held),
            self.accept.subscribe(),
            looping,
        ));
        federation.set_address(local);
        tracing::info!("XMPP: server to server on {local}, for {}", self.bind.domain);
        Ok(())
    }

    /// Bind `host` and `port` on the node's runtime and serve it with an accept loop that ends at the node's stop.
    fn open(&self, port_name: &'static str, host: &str, port: u16, direct: bool) -> Result<SocketAddr, String> {
        let acceptor = self
            .intake
            .acceptor(direct)
            .ok_or_else(|| "it has no TLS settings (the error above says why)".to_string())?;
        let target = Target::optional(LISTENER, port_name, host, port, Proto::Tcp);
        // host and port apart, so an IPv6 address needs no brackets; bound on the node's runtime from the pass's plain
        // thread, never by blocking on it (plans/archive/Runtime-Config.md §8.1)
        let address = (host.to_string(), port);
        let listener = crate::edge::on_runtime(self.runtime.handle(), BIND_LIMIT, async move {
            TcpListener::bind(address).await
        })?
        .map_err(|err| crate::port_check::explain(&target, &err))?;
        let local = listener
            .local_addr()
            .map_err(|err| format!("it has no address: {err}"))?;
        // counted from now, so a stop begun before the loop's first poll waits for it
        let looping = self.held.hold_loop();
        let listening = Listening {
            direct,
            sources: self.factory.upgrade().map_or_else(
                || Sources::new(MAX_CONNECTIONS, PER_SOURCE),
                |factory| factory.extension(|_| XmppSlot::default()).sources.clone(),
            ),
            factory: self.factory.clone(),
            routes: self.routes,
            held: Arc::clone(&self.held),
        };
        self.runtime.spawn(accept_loop(
            listener,
            Arc::clone(&self.server),
            acceptor,
            listening,
            self.accept.subscribe(),
            looping,
        ));
        tracing::info!(
            "XMPP: {} on {local}, for {}",
            if direct { "direct TLS" } else { "STARTTLS" },
            self.bind.domain
        );
        Ok(local)
    }

    /// Take new settings in place: the sessions that start after this read them ([`Server::apply`]).
    pub(crate) fn apply(&self, live: &XmppLive) {
        let mut config = config_of(&self.bind, live);
        config.federation = self.federation.is_some();
        resolved(&config);
        self.server.apply(config);
    }

    /// Serve from now on: the HTTP routes, an edge node's tunnels and the tests reach this node, with the client ports
    /// that run, in the place of any other.
    pub(crate) fn publish(&self, factory: &ExecutionContextFactory) {
        let [starttls, direct] = self.addresses();
        *lock(&factory.extension(|_| XmppSlot::default()).serving) = Some(Serving {
            node: self.id,
            server: Arc::clone(&self.server),
            intake: self.intake.clone(),
            held: Arc::clone(&self.held),
            addresses: (starttls, direct),
            s2s: self.s2s_address(),
        });
        resolved(&self.server.config());
    }

    /// Its place in the slot goes, unless a newer node has it: nothing reaches it any more.
    fn leave(&self) {
        let Some(factory) = self.factory.upgrade() else {
            return;
        };
        let slot = factory.extension(|_| XmppSlot::default());
        let mut serving = lock(&slot.serving);
        if serving.as_ref().is_some_and(|serving| serving.node == self.id) {
            *serving = None;
        }
    }

    /// Begin to stop: its client ports take no new connection and are let go at once, nothing reaches it any more, and
    /// its sessions are told `system-shutdown` after `grace`, or at once with none. Never waits.
    pub(crate) fn begin_stop(&self, grace: Option<Duration>) {
        self.stopping.store(true, Ordering::SeqCst);
        self.accept.send_replace(true);
        self.leave();
        if let Some(federation) = &self.federation {
            federation.stop();
        }
        let Some(grace) = grace else {
            self.server.stop_sessions();
            return;
        };
        let server = Arc::clone(&self.server);
        self.runtime.spawn(async move {
            tokio::time::sleep(grace).await;
            server.stop_sessions();
        });
    }

    /// What tells its sessions to end now, also once a stop has begun with a grace.
    pub(crate) fn end_now_handle(&self) -> Arc<dyn Fn() + Send + Sync> {
        let server = Arc::clone(&self.server);
        Arc::new(move || server.stop_sessions())
    }

    /// Wait up to `wait`, its stop begun, until its client ports are let go; false when they were not by then.
    pub(crate) fn released(&self, wait: Duration) -> bool {
        self.held.released(wait)
    }

    /// Wait up to `wait`, its stop begun, until its loops and every session it took have ended.
    pub(crate) fn finished(&self, wait: Duration) -> bool {
        self.held.finished(wait)
    }

    /// The sessions it holds now: over its client ports, WebSocket and tunnels.
    pub(crate) fn sessions(&self) -> usize {
        self.held.connections()
    }

    /// Each client port's address while its loop runs, in the order of [`CLIENT_PORTS`].
    pub(crate) fn addresses(&self) -> [Option<SocketAddr>; 2] {
        *lock(&self.addresses)
    }

    pub(crate) fn domain(&self) -> &str {
        &self.bind.domain
    }

    /// The s2s port's address while its loop runs.
    pub(crate) fn s2s_address(&self) -> Option<SocketAddr> {
        self.federation.as_ref().and_then(s2s::Federation::address)
    }

    /// What its row says besides its ports: why federation did not start.
    pub(crate) fn notes(&self) -> &[String] {
        &self.notes
    }
}

/// Dropped, it stops at once if its stop has not ended it already; its runtime goes last, with the tasks still on it.
impl Drop for XmppNode {
    fn drop(&mut self) {
        self.accept.send_replace(true);
        self.server.stop_sessions();
        if let Some(federation) = &self.federation {
            federation.stop();
        }
        self.leave();
    }
}

/// No node runs (plans/archive/Runtime-Config.md §3.1, off means closed): the routes, an edge node's tunnels, the edge offer
/// and the tests see none. The listener registry's XMPP entry tells it after each action that leaves nothing running.
pub(crate) fn now_off(factory: &ExecutionContextFactory) {
    if let Some(slot) = factory.extension_if_present::<XmppSlot>() {
        *lock(&slot.serving) = None;
    }
}

/// The node that serves now, when one does.
pub(crate) fn serving_of(factory: &ExecutionContextFactory) -> Option<Serving> {
    lock(&factory.extension(|_| XmppSlot::default()).serving).clone()
}

/// The server of the node that serves now, when one does.
pub(crate) fn server_of(factory: &ExecutionContextFactory) -> Option<Arc<Server>> {
    serving_of(factory).map(|serving| serving.server)
}

/// The STARTTLS and direct TLS client ports' addresses of the node that serves now, each while it runs.
pub(crate) fn addresses(factory: &ExecutionContextFactory) -> (Option<SocketAddr>, Option<SocketAddr>) {
    serving_of(factory).map_or((None, None), |serving| serving.addresses)
}

/// The s2s port's address of the node that serves now, while it federates and the port runs.
pub(crate) fn s2s_address(factory: &ExecutionContextFactory) -> Option<SocketAddr> {
    serving_of(factory).and_then(|serving| serving.s2s)
}

/// The HTTP routes, mounted whatever the XMPP server does: the upload URLs, and `/xmpp-websocket` behind its switch,
/// `xmpp-server@websocket-enabled`, read on each request (plans/archive/Runtime-Config.md §3.8, RC9). The uploads answer 404
/// while no node runs, the WebSocket as an unknown path while its switch is off or no node runs; each serves the node
/// that runs now (RC8).
pub(crate) fn routes(
    app: axum::Router<Arc<crate::http::HttpState>>,
    state: &Arc<crate::http::HttpState>,
) -> axum::Router<Arc<crate::http::HttpState>> {
    use crate::http::carried::{gated, Carried};
    // a PUT's body is read only after its slot is checked, and never past the slot's size (upload.rs)
    let app = app.route(
        &format!("{}{{token}}/{{name}}", upload::PREFIX),
        axum::routing::any(upload::handle),
    );
    app.merge(gated(
        state,
        Carried::XmppWebsocket,
        axum::Router::new().route(ws::PATH, axum::routing::get(ws::upgrade).connect(ws::upgrade)),
    ))
}

/// The client ports XMPP will bind by the merged `conf`, for the port check before the framework is built: none while
/// its XMPP server is off ([`moqui_core::comms::xmpp_domain_by`]) or on a dedicated edge node (`front`, `front_edge` or
/// `edge`), whose client ports tunnel to its local node.
pub(crate) fn listen_targets(conf: &moqui_lib::node::MNode) -> Vec<crate::port_check::Target> {
    let setting = |selector: &str| moqui_core::context::conf_env::conf_attribute(conf, selector);
    // the role by the same merged conf, not the process-wide one, as the port check reads everything else
    let edge_node = moqui_core::edge::NodeRole::parse(&setting(moqui_core::edge::NODE_ROLE)).edge_node();
    if moqui_core::comms::xmpp_domain_by(&setting).is_none() || edge_node {
        return Vec::new();
    }
    let trimmed = |selector: &str| setting(selector).trim().to_string();
    let Ok((bind, _)) = settings(&trimmed, "", "") else {
        return Vec::new();
    };
    let s2s_port = bind.s2s.as_ref().and_then(|s2s_bind| s2s_bind.listen.as_ref());
    CLIENT_PORTS
        .iter()
        .zip(&bind.ports)
        .filter_map(|((port_name, _, _), port)| {
            let (host, port) = port.as_ref()?;
            Some(Target::optional(LISTENER, port_name, host, *port, Proto::Tcp))
        })
        .chain(s2s_port.map(|(host, port)| Target::optional(LISTENER, s2s::PORT, host, *port, Proto::Tcp)))
        .collect()
}

fn tls_acceptor(runtime_dir: &std::path::Path, direct: bool) -> Result<TlsAcceptor, String> {
    let dir = runtime_dir.join("cert");
    if moqui_core::context::conf_env::instance_purpose() == "dev" {
        if let Err(err) = crate::tls::ensure_dev_cert(&dir) {
            tracing::warn!("Could not make a development certificate in {}: {err}", dir.display());
        }
    }
    let mut config = crate::tls::server_config(crate::tls::CertStore::new(dir)).map_err(|err| err.to_string())?;
    config.alpn_protocols = if direct {
        vec![b"xmpp-client".to_vec()]
    } else {
        Vec::new()
    };
    Ok(TlsAcceptor::from(Arc::new(config)))
}

/// What a client port's accept loop serves with.
struct Listening {
    /// Direct TLS, else STARTTLS.
    direct: bool,
    sources: Sources,
    factory: Weak<ExecutionContextFactory>,
    /// An all-in-one node's port: a paired node's XMPP domain goes down its link (E16).
    #[cfg_attr(not(feature = "edge"), allow(dead_code))]
    routes: bool,
    /// Its node's count of the sessions it takes.
    held: Arc<Held>,
}

/// The client ports this node's own XMPP server listens on now: STARTTLS and direct TLS, each `None` while off.
#[cfg_attr(not(feature = "edge"), allow(dead_code))]
pub(crate) fn client_ports(factory: &ExecutionContextFactory) -> (Option<u16>, Option<u16>) {
    let (starttls, direct) = addresses(factory);
    (starttls.map(|a| a.port()), direct.map(|a| a.port()))
}

/// How long a client on an all-in-one node's port has to name its XMPP domain.
#[cfg(feature = "edge")]
const DOMAIN_WAIT: Duration = Duration::from_secs(10);

/// One client connection of an all-in-one node's port (E16): down a paired node's link when it names that node's
/// XMPP domain, else served here with what was read for the domain first.
#[cfg(feature = "edge")]
async fn serve_routed(
    server: Arc<Server>,
    stream: tokio::net::TcpStream,
    peer: SocketAddr,
    acceptor: TlsAcceptor,
    listening: &Listening,
) {
    let direct = listening.direct;
    let mut stream = stream;
    // the node's stop ends a connection still naming its domain, and one piped to a paired node, as it ends a session
    let mut stop = server.stopping();
    let sniffed = tokio::select! {
        sniffed = tokio::time::timeout(DOMAIN_WAIT, crate::edge_link::xmpp_domain::sniff(&mut stream, direct)) => sniffed,
        () = stopped(&mut stop) => {
            tracing::debug!("XMPP connection from {peer} closed before it named its domain: the server stopped");
            return;
        }
    };
    let (domain, seen) = match sniffed {
        Ok(Ok(read)) => read,
        Ok(Err(err)) => {
            tracing::debug!("XMPP connection from {peer}: its start did not read: {err}");
            return;
        }
        Err(_) => {
            tracing::debug!("XMPP connection from {peer} named no domain in time");
            return;
        }
    };
    let mut held = Some(stream);
    let routed = crate::edge_link::tunnel::xmpp_to_pairing(
        &listening.factory,
        &mut held,
        peer,
        domain.as_deref(),
        &seen,
        direct,
        server.stopping(),
    );
    if routed.await {
        return;
    }
    if let Some(stream) = held {
        let _ = stream.set_nodelay(true);
        let stream = crate::edge_link::xmpp_domain::Prefixed::new(seen, stream);
        moqui_xmpp::conn::serve_stream(server, stream, peer, acceptor, direct).await;
    }
}

/// Wait until `stop` turns true: the node's accept stop, or its server's stop of the sessions.
async fn stopped(stop: &mut watch::Receiver<bool>) {
    // the node or the server holds the sender while this waits; dropped, it has stopped
    let _ = stop.wait_for(|stop| *stop).await;
}

/// Accept until the node's stop (`accept`), then let the port go before `looping` says the loop has ended. Each
/// session it takes is counted on the node until it ends; the node's server ends it ([`Server::stop_sessions`]).
async fn accept_loop(
    listener: TcpListener,
    server: Arc<Server>,
    acceptor: TlsAcceptor,
    listening: Listening,
    mut accept: watch::Receiver<bool>,
    looping: HeldGuard,
) {
    let listening = Arc::new(listening);
    let (direct, sources) = (listening.direct, listening.sources.clone());
    let address = listener.local_addr().ok();
    loop {
        let (stream, peer) = tokio::select! {
            () = stopped(&mut accept) => break,
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(err) => {
                    tracing::debug!("XMPP accept failed: {err}");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
        };
        if moqui_xmpp::conn::blocked(&server, peer.ip()) {
            continue;
        }
        let proxied = is_proxy(&listening.factory, peer.ip());
        let Some(admitted) = admit_from(&sources, peer.ip(), proxied) else {
            tracing::debug!("XMPP connection from {peer} refused: too many are open from there or in all");
            continue;
        };
        let (server, acceptor) = (Arc::clone(&server), acceptor.clone());
        let listening = Arc::clone(&listening);
        let hold = listening.held.hold_connection();
        tokio::spawn(async move {
            let _hold = hold;
            #[cfg(feature = "edge")]
            if listening.routes {
                serve_routed(server, stream, peer, acceptor, &listening).await;
                drop(admitted);
                return;
            }
            let _ = &listening;
            moqui_xmpp::conn::serve_tcp(server, stream, peer, acceptor, direct).await;
            drop(admitted);
        });
    }
    drop(listener);
    drop(looping);
    if let Some(address) = address {
        tracing::info!("XMPP client port {address} stopped");
    }
}

/// Whether this node's XMPP server runs and has the TLS of `direct` (or STARTTLS) connections, to take
/// [`serve_tunneled`] of that kind.
#[cfg_attr(not(feature = "edge"), allow(dead_code))]
pub(crate) fn running(factory: &ExecutionContextFactory, direct: bool) -> bool {
    serving_of(factory).is_some_and(|serving| serving.intake.acceptor(direct).is_some())
}

/// Serve a stream an edge node tunneled here (plans/archive/Edge-Node.md §5.4) as a client connection from `client`, on the
/// server's runtime: STARTTLS first, or TLS at once when `direct`. The client's address is the one the edge node
/// names, so a source blocked for failed sign-ins is refused and the connection is counted against it, as at
/// [`accept_loop`]. False when it was not taken (no node runs, that kind has no TLS settings, the source is blocked or
/// has too many open); the stream is then dropped, which closes it.
#[cfg_attr(not(feature = "edge"), allow(dead_code))]
pub(crate) fn serve_tunneled<S>(factory: &ExecutionContextFactory, stream: S, client: SocketAddr, direct: bool) -> bool
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let slot = factory.extension(|_| XmppSlot::default());
    let Some(Serving {
        server, intake, held, ..
    }) = lock(&slot.serving).clone()
    else {
        return false;
    };
    let Some(acceptor) = intake.acceptor(direct) else {
        return false;
    };
    // as an address on a dual-stack listener: an IPv4-mapped one counts as the IPv4 address
    let client = SocketAddr::new(client.ip().to_canonical(), client.port());
    if moqui_xmpp::conn::blocked(&server, client.ip()) {
        tracing::debug!("XMPP: a tunneled connection from {client} refused: blocked after failed sign-ins");
        return false;
    }
    let Some(admitted) = admit(&slot.sources, client.ip()) else {
        tracing::debug!("XMPP: a tunneled connection from {client} refused: too many are open from there or in all");
        return false;
    };
    // counted on the node, whose stop ends it as it ends the sessions of its own ports
    let hold = held.hold_connection();
    intake.runtime.spawn(async move {
        let _hold = hold;
        moqui_xmpp::conn::serve_stream(server, stream, client, acceptor, direct).await;
        drop(admitted);
    });
    true
}

/// The session's service calls, on a request worker.
struct HostBackend {
    factory: Weak<ExecutionContextFactory>,
}

impl Backend for HostBackend {
    /// The call runs with the session's peer as the login address ([`moqui_core::user::with_client_ip`]), so a login in
    /// it (the user's for a call as them, an app password's for PLAIN) checks the account's `ipAllowed` (SEC-COM-11).
    fn call(
        &self,
        caller: Caller,
        client: IpAddr,
        service: &str,
        parameters: Json,
    ) -> BoxFuture<'_, Result<Json, CallError>> {
        let service = service.to_string();
        Box::pin(async move {
            let result = crate::worker::on_pool(&self.factory, move |_| {
                moqui_core::user::with_client_ip(&client.to_canonical().to_string(), || {
                    run_service(&caller, &service, &parameters)
                })
            })
            .await;
            match result {
                Ok(Ok(out)) => Ok(out),
                Ok(Err(message)) => Err(CallError(message)),
                Err(err) => Err(CallError(err.message().to_string())),
            }
        })
    }

    /// A SCRAM or FAST sign-in: the login of an app password the session verified, from the session's peer
    /// ([`moqui_core::user::login_verified_app_password`]), which checks `ipAllowed` and records the sign-in; this
    /// worker's login then ends with its context.
    fn sign_in(
        &self,
        username: &str,
        client: IpAddr,
        credential: Option<&str>,
    ) -> BoxFuture<'_, Result<(), CallError>> {
        let (username, credential) = (username.to_string(), credential.map(str::to_string));
        Box::pin(async move {
            let result = crate::worker::on_pool(&self.factory, move |_| {
                moqui_core::user::with_client_ip(&client.to_canonical().to_string(), || {
                    moqui_core::user::login_verified_app_password(&username, credential.as_deref())
                })
            })
            .await;
            result.map_err(|err| CallError(err.message().to_string()))
        })
    }
}

/// Run a service as `caller` in this worker's context: its out-parameters as JSON, or its errors. A user's session
/// signed in by an app password, so each of its calls has that credential's scope, and so has the work it starts.
fn run_service(caller: &Caller, service: &str, parameters: &Json) -> Result<Result<Json, String>, CoreError> {
    let _authz = match caller {
        Caller::Internal => ExecutionContext::with_current(ExecutionContext::disable_authz),
        Caller::User(username) => {
            if let Err(err) = moqui_core::user::internal_login_scoped(username, Some(moqui_core::user::XMPP_SCOPE)) {
                return Ok(Err(format!("{username} may not sign in: {}", err.message())));
            }
            None
        }
    };
    let input: BTreeMap<String, Value> = match moqui_lib::json::parameters_from_json(parameters) {
        Value::Map(map) => map
            .into_iter()
            .filter(|(_, value)| !matches!(value, Value::Null))
            .collect(),
        _ => BTreeMap::new(),
    };
    let called = moqui_core::service::sync(service, &input);
    let errors = ExecutionContext::with_current(|ec| {
        let errors = ec.message().errors().join("; ");
        ec.message().clear_errors();
        errors
    })
    .unwrap_or_default();
    let out = match called {
        Ok(out) => out,
        Err(err) => return Ok(Err(err.message().to_string())),
    };
    if !errors.is_empty() {
        return Ok(Err(errors));
    }
    let map: serde_json::Map<String, Json> = out
        .iter()
        .map(|(key, value)| (key.clone(), moqui_lib::json::to_json(value)))
        .collect();
    Ok(Ok(Json::Object(map)))
}

/// The XMPP domains of paired node `node` by its last Configure: its own, its rooms' and its uploads'. None on a node
/// built without the edge link.
pub(crate) fn edge_domains_of(facade: &moqui_core::entity::EntityFacade, node: &str) -> Vec<String> {
    #[cfg(feature = "edge")]
    {
        crate::edge_link::tunnel::xmpp_domains(facade)
            .unwrap_or_default()
            .into_iter()
            .filter(|(paired, domain)| paired == node && !domain.is_empty())
            .flat_map(|(_, domain)| [format!("rooms.{domain}"), format!("upload.{domain}"), domain])
            .collect()
    }
    #[cfg(not(feature = "edge"))]
    {
        let _ = (facade, node);
        Vec::new()
    }
}

#[cfg(test)]
mod tests;
