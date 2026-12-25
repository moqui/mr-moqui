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

//! Federation (server to server, C3b; plans/archive/JMP-Chat.md §4.2, J2b): the host's side of [`moqui_xmpp::s2s`]. A node of
//! the XMPP server federates while `xmpp-server@s2s-enabled` is true ([`S2sBind`], part of what the node is started
//! for, since its server's [`moqui_xmpp::Outbound`] is fixed for its life):
//!
//! - **TLS.** Inbound on `xmpp-server@s2s-port` (STARTTLS) with the certificates of `runtime/cert` by name, asking for
//!   the peer's; outbound presenting the domain's own certificate ([`DomainCert`], looked up at each handshake).
//!   Peers' certificates are checked against the public roots and `xmpp-server@s2s-ca-file`'s.
//! - **Where streams go.** A remote domain's servers by SRV ([`HostResolver`], hickory with the system's
//!   configuration), connected only at public addresses ([`GuardedConnector`]) unless `xmpp-server@s2s-allow-internal`.
//! - **What comes in** goes to [`HostRouter`]: the answer to an iq this node asked ([`HostLink::request`]), the
//!   server's own iqs (ping, disco), and a message or presence to a user, which `XmppServices.receive#RemoteStanza`
//!   takes as the user does (J2c): stored in their conversation, passed to their sessions, or answered; and a message
//!   to a phone number's JID (`+15551234567@<domain>`), which its JMP bridge takes (`SmsServices.receive#JmpStanza`,
//!   plans/archive/JMP-Chat.md J3).
//! - **What goes out** of a conversation with a remote JID: the bridge `XMPP_FEDERATION`'s adapter, [`XmppAdapter`].
//! - **The link.** [`HostLink`] is installed as `moqui_core::comms::XmppLink` while the node federates, so the chat
//!   bridge adapters and the SIP engine send stanzas through it.

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use moqui_core::comms::XmppLink;
use moqui_core::context::conf_env::switch_on;
use moqui_core::entity::EntityFacade;
use moqui_core::extension::RustServiceFn;
use moqui_core::service::chat_bridge::{
    BridgeInfo, Capabilities, ChatBridgeAdapter, DeliveryKind, DeliveryOutcome, DeliveryRequest, Encryption,
    FetchedMedia,
};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::lock;
use moqui_xmpp::backend::{services, Backend, Caller};
use moqui_xmpp::minidom::Element;
use moqui_xmpp::registry::Routed;
use moqui_xmpp::s2s::cert::Tls;
use moqui_xmpp::s2s::limits::{Blocks, Source};
use moqui_xmpp::s2s::resolve::{Resolver, Srv};
use moqui_xmpp::s2s::{Connecting, Connector, S2s, S2sConfig};
use moqui_xmpp::session::xml::{attr, set_attr, stanza_error, text_el, E};
use moqui_xmpp::{framing, jids, ns, Place, Router, Server};
use rustls::client::ResolvesClientCert;
use rustls::pki_types::CertificateDer;
use rustls::sign::CertifiedKey;
use rustls::{RootCertStore, SignatureScheme};
use serde_json::{json, Value as Json};
use tokio::net::TcpListener;
use tokio::sync::{watch, Semaphore};

use super::wire::Wire;
use crate::held::{Held, HeldGuard};
use crate::tls::CertStore;

/// How long a queued stanza's work may take before its item is called applied anyway.
const ROUTE_WAIT: Duration = Duration::from_secs(60);

std::thread_local! {
    /// The work [`HostRouter::route_now`] waits for, while it routes on this thread.
    static WAITED: std::cell::RefCell<Option<Vec<mpsc::Receiver<()>>>> = const { std::cell::RefCell::new(None) };
}

/// Federate through the edge node (J4).
pub(crate) const THROUGH_EDGE: &str = "xmpp-server@s2s-through-edge";
/// The s2s port's setting.
pub(crate) const PORT: &str = "xmpp-server@s2s-port";
/// Federation's switch.
pub(crate) const ENABLED: &str = "xmpp-server@s2s-enabled";
/// The dialback secret, a generated secret the listener entry reads by its handle from the seal's store.
pub(crate) const DIALBACK_SECRET: &str = "xmpp-server@dialback-secret";

/// The settings of federation the listener entry reads, besides [`ENABLED`], [`PORT`] and [`DIALBACK_SECRET`].
pub(crate) const SELECTORS: [&str; 9] = [
    "xmpp-server@s2s-host",
    "xmpp-server@s2s-hosts",
    "xmpp-server@s2s-rate",
    "xmpp-server@s2s-burst",
    "xmpp-server@s2s-max-domains",
    "xmpp-server@s2s-idle-seconds",
    "xmpp-server@s2s-allow-internal",
    "xmpp-server@s2s-ca-file",
    "xmpp-server@s2s-require-valid-certs",
];

/// How long a DNS query of a remote domain's SRV records may take.
const QUERY_TIMEOUT: Duration = Duration::from_secs(5);

/// The dialback secret (`xmpp-server@dialback-secret`), kept out of a debug print; empty while none is set, when
/// [`S2s::new`] makes one for the process.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct DialbackSecret(Vec<u8>);

impl std::fmt::Debug for DialbackSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() {
            "DialbackSecret(unset)"
        } else {
            "DialbackSecret(set)"
        })
    }
}

/// What a node federates with, read once for its life: a change of any starts the node again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct S2sBind {
    /// The s2s port's host and port; none while `s2s-port` is empty or not a port (outbound streams still go).
    pub(crate) listen: Option<(String, u16)>,
    pub(crate) dialback_secret: DialbackSecret,
    pub(crate) rate: u32,
    pub(crate) burst: u32,
    pub(crate) max_domains: usize,
    pub(crate) idle_seconds: u64,
    pub(crate) allow_internal: bool,
    pub(crate) ca_file: String,
    pub(crate) require_valid_certs: bool,
    /// Where a remote domain's server is, before its SRV records (`s2s-hosts`: `domain=host:port`, comma separated):
    /// a private federation's servers that DNS does not name, or a test's.
    pub(crate) hosts: Vec<(String, String, u16)>,
    /// Federate through the edge node (`s2s-through-edge`, J4): no streams or port here, the stanzas queued.
    pub(crate) through_edge: bool,
}

impl S2sBind {
    /// Federation's settings by `setting` (trimmed, empty when unset), with `shared_host` (`xmpp-server@host`) for the
    /// port's host and `dialback_secret` read by its handle ([`DIALBACK_SECRET`]): none while [`ENABLED`] is not true. A
    /// setting that is not what it should be is named in `problems` and its default used.
    pub(crate) fn of(
        setting: &dyn Fn(&str) -> String,
        shared_host: &str,
        dialback_secret: &str,
        problems: &mut Vec<String>,
    ) -> Option<S2sBind> {
        if !switch_on(&setting(ENABLED)) {
            return None;
        }
        let through_edge = switch_on(&setting(THROUGH_EDGE));
        let listen = match setting(PORT) {
            _ if through_edge => None,
            text if text.is_empty() => None,
            text => match text.parse::<u16>() {
                Ok(port) => {
                    let host = [setting("xmpp-server@s2s-host"), shared_host.to_string()]
                        .into_iter()
                        .find(|host| !host.is_empty())
                        .unwrap_or_else(|| "0.0.0.0".to_string());
                    Some((host, port))
                }
                Err(_) => {
                    problems.push(format!("{PORT} {text} is not a port; the s2s port is closed"));
                    None
                }
            },
        };
        let dialback_secret = if dialback_secret.is_empty() || dialback_secret.ends_with("CHANGEME") {
            DialbackSecret::default()
        } else {
            DialbackSecret(dialback_secret.as_bytes().to_vec())
        };
        let defaults = S2sConfig::for_domains(Vec::new(), Vec::new());
        // the defaults of moqui-xmpp, as whole numbers
        let rate = super::number(setting, "xmpp-server@s2s-rate", 50_u32, problems).clamp(1, 100_000);
        let burst = super::number(setting, "xmpp-server@s2s-burst", 500_u32, problems).clamp(1, 1_000_000);
        let max_domains =
            super::number(setting, "xmpp-server@s2s-max-domains", defaults.max_domains, problems).clamp(1, 100_000);
        let idle_seconds = super::number(
            setting,
            "xmpp-server@s2s-idle-seconds",
            defaults.idle.as_secs(),
            problems,
        )
        .clamp(30, 86_400);
        let mut hosts = Vec::new();
        for entry in setting("xmpp-server@s2s-hosts")
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
        {
            let parsed = entry.split_once('=').and_then(|(domain, place)| {
                let (host, port) = place.trim().rsplit_once(':')?;
                let port = port.parse::<u16>().ok()?;
                let host = host.trim_start_matches('[').trim_end_matches(']');
                (!domain.trim().is_empty() && !host.is_empty())
                    .then(|| (domain.trim().to_lowercase(), host.to_string(), port))
            });
            match parsed {
                Some(host) => hosts.push(host),
                None => problems.push(format!(
                    "xmpp-server@s2s-hosts {entry} is not domain=host:port; it is left out"
                )),
            }
        }
        Some(S2sBind {
            hosts,
            listen,
            dialback_secret,
            rate,
            burst,
            max_domains,
            idle_seconds,
            allow_internal: switch_on(&setting("xmpp-server@s2s-allow-internal")),
            ca_file: setting("xmpp-server@s2s-ca-file"),
            require_valid_certs: switch_on(&setting("xmpp-server@s2s-require-valid-certs")),
            through_edge,
        })
    }

    /// The settings of [`S2s`] for `domains` (the first opens outbound streams).
    fn config(&self, domains: Vec<String>) -> S2sConfig {
        let mut config = S2sConfig::for_domains(domains, self.dialback_secret.0.clone());
        config.rate = f64::from(self.rate);
        config.burst = f64::from(self.burst);
        config.max_domains = self.max_domains;
        config.idle = Duration::from_secs(self.idle_seconds);
        config.require_valid_certs = self.require_valid_certs;
        config
    }
}

/// Federation on one node: its [`S2s`] (none on a local node that federates through its edge node), its router, the
/// wire its stanzas leave by, and the link it installed, and the s2s port's address while its loop runs.
pub(crate) struct Federation {
    pub(crate) s2s: Option<Arc<S2s>>,
    router: Arc<HostRouter>,
    wire: Wire,
    link: Arc<dyn XmppLink>,
    /// Remote files may be fetched from internal addresses (`s2s-allow-internal`).
    allow_internal: bool,
    address: Mutex<Option<SocketAddr>>,
}

/// Streams for `domains` (the first opens outbound streams; [`S2s::set_domains`] may change them) by `bind`, on
/// `runtime`, their certificates from `runtime_dir`'s `cert`, what comes in going to `router`: a node's own, or an edge
/// node's for its pairings.
///
/// # Errors
///
/// Returns why they cannot start: the CA file does not read, or [`S2s::new`] refuses.
pub(crate) fn streams(
    runtime: &tokio::runtime::Handle,
    runtime_dir: &Path,
    domains: Vec<String>,
    bind: &S2sBind,
    router: Arc<dyn Router>,
) -> Result<Arc<S2s>, String> {
    let roots = Arc::new(roots(&bind.ca_file)?);
    let store = Arc::new(CertStore::new(runtime_dir.join("cert")));
    let streams = Arc::new(OnceLock::new());
    let client: Arc<dyn ResolvesClientCert> = Arc::new(DomainCert {
        store: Arc::clone(&store),
        fallback: domains.first().cloned().unwrap_or_default(),
        streams: Arc::clone(&streams),
    });
    let tls = Tls::new(store, Some(client), roots);
    let connector: Arc<dyn Connector> = Arc::new(GuardedConnector {
        allow_internal: bind.allow_internal,
    });
    let resolver: Arc<dyn Resolver> = Arc::new(HostResolver {
        hosts: bind.hosts.clone(),
        resolver: OnceLock::new(),
    });
    let s2s = {
        let _entered = runtime.enter();
        S2s::new(bind.config(domains), tls, router, resolver, connector)?
    };
    let _ = streams.set(Arc::downgrade(&s2s));
    Ok(s2s)
}

impl Federation {
    /// Federation for `domains` (the node's domain first, then its rooms' and uploads') by `bind`, its streams on
    /// `runtime`, its certificates from `runtime_dir`'s `cert`. On an all-in-one node (`edge`, its factory), the
    /// streams serve its paired nodes' domains too, and what comes for them is queued to them. The link is installed
    /// at once.
    ///
    /// # Errors
    ///
    /// Returns why it cannot start: the CA file does not read, or [`S2s::new`] refuses.
    pub(crate) fn start(
        runtime: &tokio::runtime::Handle,
        runtime_dir: &Path,
        domains: Vec<String>,
        bind: &S2sBind,
        edge: Option<&Arc<moqui_core::context::ExecutionContextFactory>>,
    ) -> Result<Federation, String> {
        let router = Arc::new(HostRouter::new(
            &domains,
            runtime.clone(),
            moqui_core::comms::work_at_once(),
        ));
        let s2s = streams(
            runtime,
            runtime_dir,
            domains.clone(),
            bind,
            Arc::clone(&router) as Arc<dyn Router>,
        )?;
        #[cfg(feature = "edge")]
        if let Some(factory) = edge {
            let routes = super::edge_s2s::EdgeRoutes::start(factory, domains);
            routes.attach(&s2s);
            routes.keep_fresh(&s2s, runtime);
            let _ = router.edge.set(routes);
        }
        #[cfg(not(feature = "edge"))]
        let _ = (edge, domains);
        let wire = Wire::Streams(Arc::downgrade(&s2s));
        Ok(Federation::with_wire(Some(s2s), router, wire, bind.allow_internal))
    }

    /// Federation through the edge node (`xmpp-server@s2s-through-edge`, J4): no streams of its own; its stanzas for
    /// other servers queued up as `xmppOut`, and the edge node's `xmppIn` items routed by its router
    /// (`wire::receive_queued_stanza`).
    pub(crate) fn through_edge(
        runtime: &tokio::runtime::Handle,
        domains: &[String],
        factory: &Arc<moqui_core::context::ExecutionContextFactory>,
        allow_internal: bool,
    ) -> Federation {
        let router = Arc::new(HostRouter::new(domains, runtime.clone(), 1));
        super::wire::set_local_router(&router);
        let wire = Wire::Edge(super::wire::EdgeOut::start(factory));
        Federation::with_wire(None, router, wire, allow_internal)
    }

    fn with_wire(s2s: Option<Arc<S2s>>, router: Arc<HostRouter>, wire: Wire, allow_internal: bool) -> Federation {
        router.attach(wire.clone());
        let link: Arc<dyn XmppLink> = Arc::new(HostLink {
            wire: wire.clone(),
            router: Arc::clone(&router),
        });
        moqui_core::comms::install_xmpp_link(Arc::clone(&link));
        Federation {
            s2s,
            router,
            wire,
            link,
            allow_internal,
            address: Mutex::new(None),
        }
    }

    /// Where the server's stanzas for other servers leave.
    pub(crate) fn outbound(&self) -> Box<dyn moqui_xmpp::Outbound> {
        Box::new(self.wire.clone())
    }

    /// What a user's stanzas go to: the node's server, whose sessions take them, and its backend, whose
    /// `receive#RemoteStanza` decides.
    pub(crate) fn attach(&self, server: &Arc<Server>, backend: Arc<dyn Backend>) {
        let _ = self.router.server.set(Arc::downgrade(server));
        let _ = self.router.backend.set(Arc::clone(&backend));
        // the federation bridge now, before a first conversation needs it
        self.router.runtime.spawn(async move {
            let client = std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
            if let Err(err) = backend
                .call(Caller::Internal, client, services::FEDERATION_BRIDGE, json!({}))
                .await
            {
                tracing::warn!("XMPP s2s: the federation bridge was not made: {err}");
            }
        });
    }

    /// The blocked domains its wire keeps to.
    pub(crate) fn blocks(&self) -> Arc<Blocks> {
        match (&self.s2s, &self.wire) {
            (Some(s2s), _) => Arc::clone(&s2s.limits.blocks),
            (None, Wire::Edge(out)) => Arc::clone(&out.blocks),
            (None, Wire::Streams(_)) => Arc::default(),
        }
    }

    /// The adapter of the federation bridge, sending through its wire.
    pub(crate) fn adapter(&self) -> Arc<dyn ChatBridgeAdapter> {
        Arc::new(XmppAdapter {
            wire: self.wire.clone(),
            allow_internal: self.allow_internal,
        })
    }

    /// The s2s port's address while its loop runs.
    pub(crate) fn address(&self) -> Option<SocketAddr> {
        *lock(&self.address)
    }

    pub(crate) fn set_address(&self, address: SocketAddr) {
        *lock(&self.address) = Some(address);
    }

    /// Stop: every stream closes with `system-shutdown`, and the link goes unless a newer node's took its place.
    pub(crate) fn stop(&self) {
        if let Some(s2s) = &self.s2s {
            s2s.stop();
        }
        moqui_core::comms::remove_xmpp_link(&self.link);
    }
}

/// The roots peers' certificates are checked against: the public ones and the PEM certificates of `ca_file`.
fn roots(ca_file: &str) -> Result<RootCertStore, String> {
    use rustls::pki_types::pem::PemObject;
    let mut roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if ca_file.is_empty() {
        return Ok(roots);
    }
    let certs = CertificateDer::pem_file_iter(ca_file)
        .map_err(|err| format!("xmpp-server@s2s-ca-file {ca_file} does not read: {err}"))?;
    for cert in certs {
        let cert = cert.map_err(|err| format!("xmpp-server@s2s-ca-file {ca_file} is not PEM certificates: {err}"))?;
        roots
            .add(cert)
            .map_err(|err| format!("xmpp-server@s2s-ca-file {ca_file}: {err}"))?;
    }
    Ok(roots)
}

/// The domain's own certificate, presented to every remote server: none (a dev instance's self-signed one, no
/// certificate for the domain) leaves the stream to dialback.
#[derive(Debug)]
struct DomainCert {
    store: Arc<CertStore>,
    /// The domain before the streams run.
    fallback: String,
    /// The streams, whose primary domain (an edge node's changes with its pairings) is the one presented.
    streams: Arc<OnceLock<Weak<S2s>>>,
}

impl ResolvesClientCert for DomainCert {
    fn resolve(&self, _root_hint_subjects: &[&[u8]], _sigschemes: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> {
        let domain = self
            .streams
            .get()
            .and_then(Weak::upgrade)
            .map_or_else(|| self.fallback.clone(), |s2s| s2s.primary());
        self.store.own_for(&domain)
    }

    fn has_certs(&self) -> bool {
        true
    }
}

/// Connections to a remote server's host: at public addresses only, unless `allow_internal` (never link-local or a
/// cloud metadata address), the name looked up once and connected to at what the check returned.
struct GuardedConnector {
    allow_internal: bool,
}

impl Connector for GuardedConnector {
    fn connect<'a>(&'a self, host: &'a str, port: u16) -> Connecting<'a> {
        let allow_internal = self.allow_internal;
        let name = host.to_string();
        Box::pin(async move {
            let looked_up = tokio::task::spawn_blocking(move || {
                let addresses = if allow_internal {
                    moqui_lib::net::non_link_local_addresses(&name, port)
                } else {
                    moqui_lib::net::public_addresses(&name, port)
                };
                addresses.map_err(|err| err.to_string())
            })
            .await
            .map_err(std::io::Error::other)?;
            let addresses = looked_up.map_err(std::io::Error::other)?;
            let stream = tokio::net::TcpStream::connect(&addresses[..]).await?;
            let _ = stream.set_nodelay(true);
            let stream: Box<dyn moqui_xmpp::conn::ByteStream> = Box::new(stream);
            Ok(stream)
        })
    }
}

/// SRV lookups: a domain of `s2s-hosts` as its one STARTTLS server, else by hickory with the system's configuration;
/// with no resolver, none (each domain is its own host).
struct HostResolver {
    hosts: Vec<(String, String, u16)>,
    resolver: OnceLock<Option<hickory_resolver::TokioResolver>>,
}

impl HostResolver {
    fn resolver(&self) -> Option<&hickory_resolver::TokioResolver> {
        self.resolver
            .get_or_init(|| {
                let built = hickory_resolver::TokioResolver::builder_tokio().and_then(|mut builder| {
                    builder.options_mut().timeout = QUERY_TIMEOUT;
                    builder.build()
                });
                match built {
                    Ok(resolver) => Some(resolver),
                    Err(err) => {
                        tracing::warn!("XMPP s2s: no SRV lookups, each domain is its own host: {err}");
                        None
                    }
                }
            })
            .as_ref()
    }
}

impl Resolver for HostResolver {
    fn srv<'a>(
        &'a self,
        name: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<Srv>, String>> + Send + 'a>> {
        Box::pin(async move {
            let named = |prefix: &str| {
                let domain = name.strip_prefix(prefix)?;
                self.hosts
                    .iter()
                    .find(|(listed, _, _)| listed.eq_ignore_ascii_case(domain))
            };
            if let Some((_, host, port)) = named("_xmpp-server._tcp.") {
                return Ok(vec![Srv {
                    priority: 0,
                    weight: 0,
                    port: *port,
                    target: host.clone(),
                }]);
            }
            if named("_xmpps-server._tcp.").is_some() {
                return Ok(Vec::new());
            }
            let Some(resolver) = self.resolver() else {
                return Ok(Vec::new());
            };
            let key = hickory_resolver::proto::rr::Name::from_str_relaxed(name)
                .map_err(|err| format!("{name} is not a DNS name: {err}"))?;
            match resolver.srv_lookup(key).await {
                Ok(lookup) => Ok(lookup
                    .answers()
                    .iter()
                    .filter_map(|record| match &record.data {
                        hickory_resolver::proto::rr::RData::SRV(srv) => Some(Srv {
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

/// An iq this node asked another server, by whom it was sent to and its id: where its answer goes.
type Pending = HashMap<(String, String), mpsc::Sender<String>>;

/// Where stanzas from other servers go (in the client namespace, from an authenticated domain to one of ours).
pub(crate) struct HostRouter {
    /// The users' domain.
    domain: String,
    /// The rooms' domain.
    rooms_domain: String,
    /// The node's own domains: the users', the rooms' and the uploads'.
    own: Vec<String>,
    runtime: tokio::runtime::Handle,
    wire: OnceLock<Wire>,
    server: OnceLock<Weak<Server>>,
    backend: OnceLock<Arc<dyn Backend>>,
    pending: Mutex<Pending>,
    /// The places of the stanzas whose service call is waiting or running.
    places: Arc<Semaphore>,
    /// The corrections and retractions of other servers that were not taken, as many of theirs wait already.
    changes_refused: Arc<Mutex<moqui_xmpp::s2s::NowAndThen>>,
    /// An all-in-one node's routes for its paired nodes' domains (J4).
    #[cfg(feature = "edge")]
    edge: OnceLock<Arc<super::edge_s2s::EdgeRoutes>>,
}

impl HostRouter {
    /// A router for the node's own `domains` (the users', the rooms' and the uploads', in that order), its service calls
    /// spawned on `runtime`, those of other servers' stanzas at most `at_once` at a time.
    fn new(domains: &[String], runtime: tokio::runtime::Handle, at_once: usize) -> HostRouter {
        let own: Vec<String> = domains.iter().map(|domain| domain.trim().to_lowercase()).collect();
        HostRouter {
            domain: own.first().cloned().unwrap_or_default(),
            rooms_domain: own.get(1).cloned().unwrap_or_default(),
            own,
            runtime,
            wire: OnceLock::new(),
            server: OnceLock::new(),
            backend: OnceLock::new(),
            pending: Mutex::new(HashMap::new()),
            places: Arc::new(Semaphore::new(at_once)),
            changes_refused: Arc::default(),
            #[cfg(feature = "edge")]
            edge: OnceLock::new(),
        }
    }

    fn attach(&self, wire: Wire) {
        let _ = self.wire.set(wire);
    }

    fn reply(&self, stanza: Element) {
        let Some(wire) = self.wire.get() else {
            return;
        };
        if let Err(err) = wire.send(stanza) {
            tracing::debug!("XMPP s2s: a reply did not go: {err}");
        }
    }

    /// Whether a stanza the edge node queued from `domain`'s stream may be routed here: one from that domain, which is
    /// another server's and not blocked. The node's own domains never send to it through the edge node, whatever the
    /// edge node's streams authenticated.
    pub(super) fn takes_from(&self, domain: &str, stanza: &Element) -> Result<(), String> {
        let from = jids::parse(&attr(stanza, "from"))
            .map(|from| from.domain.to_lowercase())
            .ok_or_else(|| "it names no sender".to_string())?;
        if from != domain {
            return Err(format!("it is from {from}, on {domain}'s stream"));
        }
        if self.own.iter().any(|own| own == domain) {
            return Err(format!("{domain} is a domain of this server"));
        }
        if self.wire.get().is_some_and(|wire| wire.is_blocked(domain)) {
            return Err(format!("{domain} is blocked"));
        }
        Ok(())
    }

    /// Run `task` on the router's runtime, `place` kept until it ends: spawned, or, inside [`HostRouter::route_now`],
    /// waited for there.
    fn run(&self, place: Place, task: impl std::future::Future<Output = ()> + Send + 'static) {
        let task = async move {
            let _place = place;
            task.await;
        };
        let waited = WAITED.with(|waited| waited.borrow().is_some());
        if !waited {
            self.runtime.spawn(task);
            return;
        }
        let (done, finished) = mpsc::channel();
        self.runtime.spawn(async move {
            task.await;
            let _ = done.send(());
        });
        WAITED.with(|waited| {
            if let Some(list) = waited.borrow_mut().as_mut() {
                list.push(finished);
            }
        });
    }

    /// Route `stanza` from `domain` as [`Router::route`] does, and wait for what it does (the service calls, the
    /// sessions' copies, the answers sent) to end: a stanza the edge node queued, applied in its order (J4). Called
    /// from a plain thread, never the router's runtime.
    pub(crate) fn route_now(&self, domain: &str, stanza: Element) {
        WAITED.with(|waited| *waited.borrow_mut() = Some(Vec::new()));
        // one at a time by its thread: no place needed
        self.route(domain, stanza, Place::default());
        let tasks = WAITED.with(|waited| waited.borrow_mut().take()).unwrap_or_default();
        for task in tasks {
            if task.recv_timeout(ROUTE_WAIT).is_err() {
                tracing::warn!(
                    "XMPP s2s: a queued stanza's work did not end within {} s",
                    ROUTE_WAIT.as_secs()
                );
            }
        }
    }

    /// An iq to the server itself (no user): [`server_answer`].
    fn server_iq(&self, iq: &Element) {
        self.reply(server_answer(iq));
    }
}

/// The answer to an iq to the server itself (no user): ping and its disco#info answered, anything else
/// `service-unavailable`. An edge node answers its paired nodes' domains' the same, whether they are up or not.
pub(crate) fn server_answer(iq: &Element) -> Element {
    let to = attr(iq, "to");
    let from = attr(iq, "from");
    let result = || {
        E::new("iq", ns::CLIENT)
            .a("type", "result")
            .a("id", attr(iq, "id"))
            .a("from", to.clone())
            .a("to", from.clone())
    };
    if attr(iq, "type") == "get" && iq.has_child("ping", ns::PING) {
        return result().build();
    }
    if attr(iq, "type") == "get" {
        if let Some(query) = iq.get_child("query", ns::DISCO_INFO) {
            if attr(query, "node").is_empty() {
                let info = E::new("query", ns::DISCO_INFO)
                    .c(E::new("identity", ns::DISCO_INFO)
                        .a("category", "server")
                        .a("type", "im")
                        .a("name", "Moqui"))
                    .c(E::new("feature", ns::DISCO_INFO).a("var", ns::DISCO_INFO))
                    .c(E::new("feature", ns::DISCO_INFO).a("var", ns::PING));
                return result().c(info).build();
            }
        }
    }
    stanza_error(iq, "cancel", "service-unavailable", None)
}

impl Router for HostRouter {
    fn place(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = Place> + Send + '_>> {
        Box::pin(Place::of(&self.places))
    }

    fn route(&self, domain: &str, stanza: Element, place: Place) {
        #[cfg(feature = "sip")]
        let mut place = place;
        let kind = attr(&stanza, "type");
        if stanza.name() == "iq" && matches!(kind.as_str(), "result" | "error") {
            let key = (attr(&stanza, "from").to_lowercase(), attr(&stanza, "id"));
            if let Some(answer) = lock(&self.pending).remove(&key) {
                let _ = answer.send(String::from(&stanza));
            }
            return;
        }
        let to = jids::parse(&attr(&stanza, "to"));
        // an all-in-one node's paired node's domain: queued to it
        #[cfg(feature = "edge")]
        if let Some(edge) = self.edge.get() {
            if let Some((node, room)) = to.as_ref().and_then(|to| edge.node_of(&to.domain.to_lowercase())) {
                return edge.route_to(domain, stanza, node, room, place);
            }
        }
        let to_server = to.as_ref().is_some_and(|to| to.node.is_none() && to.resource.is_none());
        // a localpart beginning with + is a phone number's (plans/archive/JMP-Chat.md D-J3), never a user's: the JMP bridge (J3)
        // takes its number's stanzas; any other is not found
        let to_number = to
            .as_ref()
            .is_some_and(|to| to.domain == self.domain && to.node.as_deref().is_some_and(|node| node.starts_with('+')));
        if to_number {
            // a call (J5): a Jingle iq or a JMI message goes to this process's SIP engine
            #[cfg(feature = "sip")]
            if kind != "error" && crate::sip::jingle_stanza(domain, &stanza, &mut place) {
                return;
            }
            // a message, or an error answering one the number sent (its delivery fails, JMP-Chat2 JC1)
            if stanza.name() == "message" {
                if let Some(to) = to {
                    self.to_number(domain, to, stanza, place);
                }
            } else if stanza.name() == "iq" && matches!(kind.as_str(), "get" | "set") {
                // no SIP engine here for a Jingle iq; the bot's commands are J7's
                self.reply(stanza_error(&stanza, "cancel", "service-unavailable", None));
            }
            return;
        }
        if stanza.name() == "iq" && matches!(kind.as_str(), "get" | "set") {
            if to_server {
                return self.server_iq(&stanza);
            }
            // an iq to a user's client (a disco, Jingle) is not passed on yet
            return self.reply(stanza_error(&stanza, "cancel", "service-unavailable", None));
        }
        // a message or presence returned to a user or a room: neither takes one, so it costs no work
        if !matches!(stanza.name(), "message" | "presence") || kind == "error" {
            return;
        }
        match to {
            Some(user) if user.domain == self.domain && user.node.is_some() => {
                self.to_user(domain, user, stanza, place)
            }
            Some(room) if room.domain == self.rooms_domain && room.node.is_some() => {
                self.to_room(domain, room, stanza, place)
            }
            _ => tracing::debug!(
                "XMPP s2s: a {} from {domain} to {} is not taken",
                stanza.name(),
                attr(&stanza, "to")
            ),
        }
    }
}

impl HostRouter {
    /// A message or presence from `domain` to the local `user`: `receive#RemoteStanza` decides (on a request worker),
    /// then it goes to the user's sessions, or an answer goes back.
    fn to_user(&self, domain: &str, user: jids::Address, stanza: Element, place: Place) {
        let (Some(backend), Some(node)) = (self.backend.get().cloned(), user.node.clone()) else {
            return;
        };
        let receipt = stanza
            .get_child("received", ns::RECEIPTS)
            .map(|received| attr(received, "id"))
            .unwrap_or_default();
        let body = stanza
            .get_child("body", ns::CLIENT)
            .map(Element::text)
            .unwrap_or_default();
        let links: Vec<String> = stanza
            .children()
            .filter(|child| child.is("x", ns::OOB))
            .filter_map(|oob| oob.get_child("url", ns::OOB).map(Element::text))
            .take(10)
            .collect();
        let parameters = json!({
            "domain": domain, "from": attr(&stanza, "from"), "to": attr(&stanza, "to"), "username": jids::unescape_node(&node),
            "stanza": stanza.name(), "type": attr(&stanza, "type"), "id": attr(&stanza, "id"), "body": body,
            "receivedId": receipt, "oobList": links, "replaceId": named(&stanza, "replace", ns::CORRECT),
            "retractId": named(&stanza, "retract", ns::RETRACT),
        });
        let server = self.server.get().cloned();
        let wire = self.wire.get().cloned();
        let domain = domain.to_string();
        let changes_refused = Arc::clone(&self.changes_refused);
        self.run(place, async move {
            let client = std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
            let answer = match backend
                .call(Caller::Internal, client, services::RECEIVE_REMOTE, parameters)
                .await
            {
                Ok(answer) => answer,
                Err(err) => {
                    tracing::debug!("XMPP s2s: a stanza from {} was not taken: {err}", attr(&stanza, "from"));
                    return try_later(wire.as_ref(), &stanza);
                }
            };
            let text = |field: &str| moqui_xmpp::backend::text(&answer, field);
            log_refused_change(&changes_refused, &domain, &text("reasonCode"));
            match text("outcome").as_str() {
                "route" => {
                    let Some(server) = server.and_then(|server| server.upgrade()) else {
                        return;
                    };
                    to_sessions(&server, &text("userId"), &domain, &stanza);
                }
                "reply" => {
                    let Some(wire) = wire else {
                        return;
                    };
                    if let Err(err) = wire.send(presence_reply(&stanza, &text("reply"), &text("show"))) {
                        tracing::debug!("XMPP s2s: a presence answer did not go: {err}");
                    }
                }
                outcome => tracing::debug!(
                    "XMPP s2s: a {} from {} {outcome}: {}",
                    stanza.name(),
                    attr(&stanza, "from"),
                    text("reasonCode")
                ),
            }
        });
    }
}

/// Log, now and then for each server, that a change of `domain`'s to a message that is not here was not taken.
fn log_refused_change(refused: &Mutex<moqui_xmpp::s2s::NowAndThen>, domain: &str, reason: &str) {
    if reason != "targetMissing" {
        return;
    }
    if let Some(count) = lock(refused).count(domain, std::time::Instant::now()) {
        tracing::warn!(
            "XMPP s2s: {domain} corrects or takes back messages that are not here, and as many wait for theirs already: \
             {count} not taken (logged at most every {} minutes for a server)",
            moqui_xmpp::s2s::LOG_EVERY.as_secs() / 60
        );
    }
}

impl HostRouter {
    /// A message from `domain` to a phone number's JID: the number's `sms-jmp` bridge takes it
    /// (`SmsServices.receive#JmpStanza`, on a request worker); a number no JMP bridge has is not found.
    fn to_number(&self, domain: &str, number: jids::Address, stanza: Element, place: Place) {
        let Some(backend) = self.backend.get().cloned() else {
            return;
        };
        let text_of =
            |name: &str, namespace: &str| stanza.get_child(name, namespace).map(Element::text).unwrap_or_default();
        let receipt = stanza
            .get_child("received", ns::RECEIPTS)
            .map(|received| attr(received, "id"))
            .unwrap_or_default();
        let links: Vec<String> = stanza
            .children()
            .filter(|child| child.is("x", ns::OOB))
            .filter_map(|oob| oob.get_child("url", ns::OOB).map(Element::text))
            .take(10)
            .collect();
        // a group text's numbers (XEP-0033)
        let addresses: Vec<String> = stanza
            .get_child("addresses", ns::ADDRESSES)
            .map(|list| {
                list.children()
                    .filter(|address| address.is("address", ns::ADDRESSES))
                    .map(|address| attr(address, "jid"))
                    .filter(|jid| !jid.is_empty())
                    .take(20)
                    .collect()
            })
            .unwrap_or_default();
        // an error's condition (RFC 6120 §8.3)
        let condition = stanza
            .get_child("error", ns::SERVER)
            .or_else(|| stanza.get_child("error", ns::CLIENT))
            .and_then(|error| error.children().find(|child| child.ns() == ns::STANZAS))
            .map(|condition| condition.name().to_string())
            .unwrap_or_default();
        let parameters = json!({
            "domain": domain, "from": attr(&stanza, "from"), "number": number.node.clone().unwrap_or_default(),
            "stanza": stanza.name(), "type": attr(&stanza, "type"), "id": attr(&stanza, "id"),
            "body": text_of("body", ns::CLIENT), "receivedId": receipt, "oobList": links, "addressList": addresses,
            "errorCondition": condition,
        });
        let wire = self.wire.get().cloned();
        self.run(place, async move {
            let client = std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
            let answer = match backend
                .call(Caller::Internal, client, services::RECEIVE_JMP, parameters)
                .await
            {
                Ok(answer) => answer,
                Err(err) => {
                    tracing::warn!("XMPP s2s: a text from {} was not taken: {err}", attr(&stanza, "from"));
                    return try_later(wire.as_ref(), &stanza);
                }
            };
            let text = |field: &str| moqui_xmpp::backend::text(&answer, field);
            if text("outcome") == "accepted" {
                return;
            }
            tracing::debug!(
                "XMPP s2s: a message from {} to a number: {}",
                attr(&stanza, "from"),
                text("reasonCode")
            );
            // never an error for an error
            if text("reasonCode") == "notFound" && attr(&stanza, "type") != "error" {
                if let Some(wire) = wire {
                    let _ = wire.send(stanza_error(&stanza, "cancel", "item-not-found", None));
                }
            }
        });
    }

    /// A presence or groupchat message from `domain` to a room (XEP-0045): `receive#RemoteStanza` decides, then the
    /// joiner gets the occupants' presence, its own and the subject; a leaver its unavailable presence; a refused join
    /// its error; an occupant's message goes to every occupant from its nickname.
    fn to_room(&self, domain: &str, room: jids::Address, stanza: Element, place: Place) {
        let (Some(backend), Some(node)) = (self.backend.get().cloned(), room.node.clone()) else {
            return;
        };
        let Some(chat_room_id) = jids::room_id(&node) else {
            return;
        };
        let room_jid = room.bare();
        let body = stanza
            .get_child("body", ns::CLIENT)
            .map(Element::text)
            .unwrap_or_default();
        let links: Vec<String> = stanza
            .children()
            .filter(|child| child.is("x", ns::OOB))
            .filter_map(|oob| oob.get_child("url", ns::OOB).map(Element::text))
            .take(10)
            .collect();
        let parameters = json!({
            "domain": domain, "from": attr(&stanza, "from"), "to": attr(&stanza, "to"), "stanza": stanza.name(),
            "type": attr(&stanza, "type"), "id": attr(&stanza, "id"), "body": body, "oobList": links,
            "chatRoomId": chat_room_id, "roomJid": room_jid, "nick": room.resource.clone().unwrap_or_default(),
            "replaceId": named(&stanza, "replace", ns::CORRECT), "retractId": named(&stanza, "retract", ns::RETRACT),
        });
        let wire = self.wire.get().cloned();
        let domain = domain.to_string();
        let changes_refused = Arc::clone(&self.changes_refused);
        self.run(place, async move {
            let Some(wire) = wire else {
                return;
            };
            let client = std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
            let answer = match backend
                .call(Caller::Internal, client, services::RECEIVE_REMOTE, parameters)
                .await
            {
                Ok(answer) => answer,
                Err(err) => {
                    tracing::debug!("XMPP s2s: a stanza to a room was not taken: {err}");
                    return try_later(Some(&wire), &stanza);
                }
            };
            let reason = moqui_xmpp::backend::text(&answer, "reasonCode");
            log_refused_change(&changes_refused, &domain, &reason);
            // each sent as it is made, so a room's many occupants cost the memory of what waits, not of all their copies
            room_answer(&stanza, &room_jid, &answer, &mut |out| {
                if let Err(err) = wire.send(out) {
                    tracing::debug!("XMPP s2s: a room's stanza did not go: {err}");
                }
            });
        });
    }
}

/// The message a child of `stanza` is about: its `id`, empty when it has no such child.
fn named(stanza: &Element, name: &str, namespace: &str) -> String {
    stanza
        .get_child(name, namespace)
        .map(|child| attr(child, "id"))
        .unwrap_or_default()
}

/// Return `stanza`, a message whose service failed (its database, or a server with too much to do), to its sender to try
/// again.
fn try_later(wire: Option<&Wire>, stanza: &Element) {
    let returned = stanza.name() == "message" && attr(stanza, "type") != "error";
    if let Some(wire) = wire.filter(|_| returned) {
        if let Err(err) = wire.send(stanza_error(stanza, "wait", "resource-constraint", None)) {
            tracing::debug!("XMPP s2s: a message's return did not go: {err}");
        }
    }
}

/// A room's presence of `nick` to `to` (XEP-0045 §7): `own` with status 110, `gone` unavailable.
fn occupant_presence(room_jid: &str, nick: &str, to: &str, own: bool, gone: bool) -> Element {
    let role = if gone { "none" } else { "participant" };
    let codes: &[&str] = if own { &["110"] } else { &[] };
    presence_of(room_jid, nick, to, ("none", role), codes, gone)
}

/// A room's presence of `nick` to `to` with an affiliation and role and status `codes`.
fn presence_of(
    room_jid: &str,
    nick: &str,
    to: &str,
    (affiliation, role): (&str, &str),
    codes: &[&str],
    gone: bool,
) -> Element {
    let mut x = E::new("x", ns::MUC_USER).c(E::new("item", ns::MUC_USER)
        .a("affiliation", affiliation)
        .a("role", role));
    for code in codes {
        x = x.c(E::new("status", ns::MUC_USER).a("code", *code));
    }
    let mut out = E::new("presence", ns::CLIENT)
        .a("from", format!("{room_jid}/{nick}"))
        .a("to", to);
    if gone {
        out = out.a("type", "unavailable");
    }
    out.c(x).build()
}

/// The most a child of another server's stanza may weigh ([`framing::weight`]) to be passed on, and all of them.
const PASSED_CHILD: usize = 8 * 1024;
const PASSED_CHILDREN: usize = 32 * 1024;
/// The most a message with no text may weigh to go to a user's sessions as it is: an OMEMO one names each device.
const PASSED_MESSAGE: usize = 128 * 1024;
/// A link's preview in the message that has the link (XEP-0511).
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// The children of `stanza` that `taken` says are passed on, each and together within [`PASSED_CHILD`] and
/// [`PASSED_CHILDREN`]; a longer one is left out.
fn passed_children(stanza: &Element, taken: fn(&str, &str) -> bool) -> Vec<Element> {
    let mut left = PASSED_CHILDREN;
    stanza
        .children()
        .filter(|child| taken(child.name(), &child.ns()))
        .filter(|child| {
            let bytes = framing::weight(child);
            let fits = bytes <= PASSED_CHILD.min(left);
            if fits {
                left -= bytes;
            }
            fits
        })
        .cloned()
        .collect()
}

/// What an occupant's message to a room passes on besides its text and links: what it replies to, corrects, takes back or
/// reacts to, its ids, receipts and marks, hints, and the previews of its links.
fn passed_to_room(name: &str, namespace: &str) -> bool {
    matches!(
        (name, namespace),
        ("reply", ns::REPLY)
            | ("fallback", ns::FALLBACK)
            | ("replace", ns::CORRECT)
            | ("retract", ns::RETRACT)
            | ("reactions", ns::REACTIONS)
            | ("origin-id", ns::SID)
            | ("thread", ns::CLIENT)
            | (_, ns::RECEIPTS | ns::MARKERS | ns::CHATSTATES | ns::HINTS)
            | ("reference", "urn:xmpp:reference:0")
            | ("unstyled", "urn:xmpp:styling:0")
            | ("Description", RDF)
    )
}

/// What a contact's presence passes on to the user's sessions: its state, and what an app shows of the contact.
fn passed_to_user(name: &str, namespace: &str) -> bool {
    matches!(
        (name, namespace),
        ("show" | "status" | "priority", ns::CLIENT)
            | ("c", ns::CAPS)
            | ("x", "vcard-temp:x:update")
            | ("nick", "http://jabber.org/protocol/nick")
            | ("idle", "urn:xmpp:idle:1")
            | ("delay", ns::DELAY)
    )
}

/// Pass `stanza` from `domain` to the sessions of user `user_id`, as another user's is
/// ([`moqui_xmpp::registry::Registry::route`]): within the domain's allowance for the user, never closing a session whose
/// queue is full, a presence with what [`passed_to_user`] names.
fn to_sessions(server: &Server, user_id: &str, domain: &str, stanza: &Element) {
    let from = attr(stanza, "from");
    let sender = jids::parse(&from).map(|from| from.bare()).unwrap_or_default();
    let stanza = if stanza.name() == "presence" {
        E::new("presence", ns::CLIENT)
            .a("from", from.clone())
            .a("to", attr(stanza, "to"))
            .ao("id", stanza.attr("id").filter(|id| id.len() <= 1024))
            .ao("type", stanza.attr("type"))
            .cs(passed_children(stanza, passed_to_user))
            .build()
    } else if framing::weight(stanza) > PASSED_MESSAGE {
        tracing::debug!("XMPP s2s: a message from {from} is too large to pass on");
        return;
    } else {
        stanza.clone()
    };
    // contacts announce themselves all at once: each one's presence counts alone, the domain's rate holding for them all
    let counted_by = if stanza.name() == "presence" { sender.as_str() } else { domain };
    for entry in server.registry.sessions_of(user_id) {
        // one waiting for its resumption is offline to others, as to another user here
        if entry.is_detached() {
            continue;
        }
        let routed = server.registry.route(counted_by, &sender, &entry, stanza.clone());
        if routed != Routed::Sent {
            tracing::debug!("XMPP s2s: a {} from {from} not passed on: {routed:?}", stanza.name());
        }
    }
}

/// Give `send` what a room sends for `receive#RemoteStanza`'s `answer` to `stanza` (XEP-0045 §7), one stanza after
/// another. A message goes to each occupant with the text and links the service took, and what [`passed_to_room`] names.
fn room_answer(stanza: &Element, room_jid: &str, answer: &Json, send: &mut dyn FnMut(Element)) {
    let text = |field: &str| moqui_xmpp::backend::text(answer, field);
    let from = attr(stanza, "from");
    let nick = jids::parse(&attr(stanza, "to"))
        .and_then(|to| to.resource)
        .unwrap_or_default();
    let occupants = || moqui_xmpp::backend::list(answer, "occupantList");
    match text("outcome").as_str() {
        "joined" => {
            let joined = from.to_lowercase();
            for occupant in occupants() {
                if moqui_xmpp::backend::text(occupant, "jid") != joined {
                    let nick = moqui_xmpp::backend::text(occupant, "nick");
                    send(occupant_presence(room_jid, &nick, &from, false, false));
                }
            }
            send(occupant_presence(room_jid, &nick, &from, true, false));
            send(
                E::new("message", ns::CLIENT)
                    .a("type", "groupchat")
                    .a("from", room_jid)
                    .a("to", from.clone())
                    .c(text_el("subject", ns::CLIENT, text("subject")))
                    .build(),
            );
        }
        "left" => send(occupant_presence(room_jid, &nick, &from, true, true)),
        "reflect" => {
            let links = moqui_xmpp::backend::list(answer, "oobList");
            let links = links
                .iter()
                .filter_map(|link| link.as_str())
                .map(|link| E::new("x", ns::OOB).c(text_el("url", ns::OOB, link)).build());
            // a message that is only its files has no text
            let body = Some(text("body")).filter(|body| !body.is_empty());
            let body = body.map(|body| text_el("body", ns::CLIENT, body));
            let message = E::new("message", ns::CLIENT)
                .a("type", "groupchat")
                .ao("id", stanza.attr("id").filter(|id| id.len() <= 1024))
                .a("from", format!("{room_jid}/{}", text("nick")))
                .cs(body)
                .cs(links)
                .cs(passed_children(stanza, passed_to_room))
                .build();
            // then the changes that waited for it
            let changes = moqui_xmpp::backend::list(answer, "changeList");
            let changes = changes.iter().map(|change| change_message(room_jid, change));
            for message in std::iter::once(message).chain(changes) {
                for occupant in occupants() {
                    send(sent_to(&message, &moqui_xmpp::backend::text(occupant, "jid")));
                }
            }
        }
        "refused" if stanza.name() == "presence" && attr(stanza, "type").is_empty() => {
            let (kind, condition) = match text("reasonCode").as_str() {
                "nickTaken" => ("cancel", "conflict"),
                "badNick" => ("modify", "jid-malformed"),
                // taken out by a moderator (XEP-0045 §7.2.7)
                "removed" => ("auth", "forbidden"),
                // as a room at its most occupants (XEP-0045 §7.2.9)
                "roomFull" => ("wait", "service-unavailable"),
                _ => ("auth", "registration-required"),
            };
            send(stanza_error(stanza, kind, condition, None));
        }
        _ => {}
    }
}

/// A copy of `stanza` to `to`.
fn sent_to(stanza: &Element, to: &str) -> Element {
    let mut copy = stanza.clone();
    set_attr(&mut copy, "to", to);
    copy
}

/// The correction (XEP-0308, `replaceId`) or retraction (XEP-0424, `retractId`) `change` of an occupant's message, as the
/// room passes it on after it waited for that message: from its sender's `nick`, with its `id` and `body`.
fn change_message(room_jid: &str, change: &Json) -> Element {
    let given = |name: &str| Some(moqui_xmpp::backend::text(change, name)).filter(|text| !text.is_empty());
    let message = E::new("message", ns::CLIENT)
        .a("type", "groupchat")
        .ao("id", given("id"))
        .a("from", format!("{room_jid}/{}", given("nick").unwrap_or_default()))
        .cs(given("body").map(|body| text_el("body", ns::CLIENT, body)));
    match given("retractId") {
        // its text is for the apps that do not know retractions
        Some(id) => message
            .c(E::new("retract", ns::RETRACT).a("id", id))
            .c(E::new("fallback", ns::FALLBACK).a("for", ns::RETRACT))
            .build(),
        None => message
            .c(E::new("replace", ns::CORRECT).a("id", given("replaceId").unwrap_or_default()))
            .build(),
    }
}

/// A room's stanza of `kind` to someone on another server (XEP-0045): `removed` by a moderator (§9.1, who does not come
/// back uninvited), `closed` to other servers (§9.4's status), or an `invite` from `from` (§7.8.2).
fn room_notice(kind: &str, room_jid: &str, to: &str, nick: &str, from: &str) -> Option<Element> {
    match kind {
        "removed" => Some(presence_of(
            room_jid,
            nick,
            to,
            ("outcast", "none"),
            &["110", "301"],
            true,
        )),
        "closed" => Some(presence_of(room_jid, nick, to, ("none", "none"), &["110", "322"], true)),
        "invite" => {
            let invite = E::new("invite", ns::MUC_USER).a("from", from);
            Some(
                E::new("message", ns::CLIENT)
                    .a("from", room_jid)
                    .a("to", to)
                    .c(E::new("x", ns::MUC_USER).c(invite))
                    .build(),
            )
        }
        _ => None,
    }
}

pub(super) fn register_services(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, send_room_notice)
}

/// `XmppServices.send#RoomNotice`: a federated room's stanzas to people on other servers, through this node's link. One
/// that does not go is logged, as is a node that does not federate: the change they tell of holds without them.
///
/// # Errors
///
/// None: a failure is logged.
pub fn send_room_notice(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let text = |value: Option<&Value>| value.map(to_plain_string).unwrap_or_default();
    let given = |name: &str| text(parameters.get(name));
    let (kind, room) = (given("kind"), given("chatRoomId"));
    let room_jid = format!("{}@{}", jids::room_node(&room), given("roomsDomain"));
    let Some(Value::List(list)) = parameters.get("toList") else {
        return Ok(BTreeMap::new());
    };
    let Some(link) = moqui_core::comms::xmpp_link() else {
        tracing::info!("XMPP s2s: room {room}'s {kind} notices did not go: this node does not federate");
        return Ok(BTreeMap::new());
    };
    let change = parameters.get("change").filter(|_| kind == "change");
    let change = change.map(|change| change_message(&room_jid, &moqui_lib::json::to_json(change)));
    for person in list.iter() {
        let Value::Map(person) = person else {
            continue;
        };
        let (to, nick) = (text(person.get("jid")), text(person.get("nick")));
        let stanza = match &change {
            Some(change) => Some(sent_to(change, &to)),
            None => room_notice(&kind, &room_jid, &to, &nick, &given("fromJid")),
        };
        let Some(stanza) = stanza else {
            continue;
        };
        if let Err(err) = link.send(&String::from(&stanza)) {
            tracing::debug!("XMPP s2s: room {room}'s {kind} notice to {to} did not go: {err}");
        }
    }
    Ok(BTreeMap::new())
}

/// The presence `receive#RemoteStanza` answers a presence with: `subscribed` from the user's bare JID, or the user's
/// availability (`available` with `show`, or `unavailable`) from their JID's `moqui` resource.
fn presence_reply(presence: &Element, reply: &str, show: &str) -> Element {
    let user = jids::parse(&attr(presence, "to"))
        .map(|to| to.bare())
        .unwrap_or_default();
    let to = jids::parse(&attr(presence, "from"))
        .map(|from| from.bare())
        .unwrap_or_default();
    let mut answer = E::new("presence", ns::CLIENT).a("to", to);
    match reply {
        "subscribed" => answer = answer.a("type", "subscribed").a("from", user),
        "unavailable" => answer = answer.a("type", "unavailable").a("from", format!("{user}/moqui")),
        _ => {
            answer = answer.a("from", format!("{user}/moqui"));
            if matches!(show, "away" | "dnd" | "xa") {
                answer = answer.c(text_el("show", ns::CLIENT, show));
            }
        }
    }
    answer.build()
}

/// The adapter of `XMPP_FEDERATION`: a message of a conversation with a remote JID goes to it from the user's bare JID
/// (the mapping's `externalRoomId`, `local/remote`), asking for a receipt (XEP-0184), whose answer marks the delivery;
/// each of its files after it as a link to the file's signed URL (XEP-0066, the body the link, as XMPP apps show a
/// file). A remote's file links are fetched at public addresses only, as the SMS adapters fetch theirs. Edits,
/// deletes and reactions are not carried.
struct XmppAdapter {
    wire: Wire,
    allow_internal: bool,
}

/// The longest a remote file fetch may take.
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);

impl XmppAdapter {
    /// A `chat` message from `local` to `remote` with `id`: its text, or a file's link.
    fn message(id: &str, local: &str, remote: &str, body: &str, link: bool) -> Element {
        let mut message = E::new("message", ns::CLIENT)
            .a("type", "chat")
            .a("id", id)
            .a("from", local)
            .a("to", remote)
            .c(text_el("body", ns::CLIENT, body));
        if link {
            message = message.c(E::new("x", ns::OOB).c(text_el("url", ns::OOB, body)));
        }
        message.c(E::new("request", ns::RECEIPTS)).build()
    }

    /// A federated room's message (its mapping is the room's JID): to each user of another server in it, from the
    /// sender's nickname, its text and its files' links.
    fn deliver_room(&self, request: &DeliveryRequest) -> DeliveryOutcome {
        let room_jid = request.external_room_id.as_str();
        let mut parameters = std::collections::BTreeMap::new();
        parameters.insert(
            "chatRoomId".to_string(),
            moqui_lib::object::Value::string(&request.chat_room_id),
        );
        let occupants: Vec<String> =
            match moqui_core::service::sync("org.moqui.chat.XmppServices.get#RemoteOccupants", &parameters) {
                Ok(out) => match out.get("occupantList") {
                    Some(moqui_lib::object::Value::List(list)) => list
                        .iter()
                        .filter_map(|occupant| match occupant {
                            moqui_lib::object::Value::Map(map) => {
                                map.get("jid").and_then(|jid| jid.as_str()).map(str::to_string)
                            }
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                },
                Err(err) => {
                    return DeliveryOutcome::Retry {
                        error: format!("the room's occupants: {err}"),
                        not_connected: false,
                    }
                }
            };
        let id = format!("moqui-{}", request.chat_bridge_delivery_id);
        if occupants.is_empty() {
            // nobody of another server is in it now: nothing to send, done
            return DeliveryOutcome::Accepted { remote_event_id: id };
        }
        let text = request.text.as_deref().unwrap_or("").trim().to_string();
        let links = match Self::file_links(request) {
            Ok(links) => links,
            Err(err) => {
                return DeliveryOutcome::Retry {
                    error: format!("the files' links: {err}"),
                    not_connected: false,
                }
            }
        };
        let Some(s2s) = self.wire.ready() else {
            return DeliveryOutcome::Retry {
                error: "XMPP federation is off".to_string(),
                not_connected: true,
            };
        };
        let nick: String = request
            .sender_name
            .as_deref()
            .unwrap_or("someone")
            .chars()
            .filter(|c| !c.is_control() && *c != '/')
            .take(64)
            .collect();
        let nick = if nick.trim().is_empty() { "someone" } else { nick.trim() };
        let from = format!("{room_jid}/{nick}");
        let bodies: Vec<(String, bool)> = std::iter::once(text)
            .filter(|text| !text.is_empty())
            .map(|text| (text, false))
            .chain(links.into_iter().map(|link| (link, true)))
            .collect();
        for occupant in &occupants {
            for (index, (body, link)) in bodies.iter().enumerate() {
                let message_id = if index == 0 {
                    id.clone()
                } else {
                    format!("{id}-{index}")
                };
                let mut message = E::new("message", ns::CLIENT)
                    .a("type", "groupchat")
                    .a("id", message_id)
                    .a("from", from.clone())
                    .a("to", occupant.clone())
                    .c(text_el("body", ns::CLIENT, body.clone()));
                if *link {
                    message = message.c(E::new("x", ns::OOB).c(text_el("url", ns::OOB, body.clone())));
                }
                if let Err(err) = s2s.send(message.build()) {
                    tracing::debug!("XMPP s2s: a room's message to {occupant} did not go: {err}");
                }
            }
        }
        DeliveryOutcome::Accepted { remote_event_id: id }
    }

    /// The signed URLs of the files of the event `request` sends.
    fn file_links(request: &DeliveryRequest) -> Result<Vec<String>, String> {
        if request.attachments.is_empty() {
            return Ok(Vec::new());
        }
        let mut parameters = std::collections::BTreeMap::new();
        parameters.insert(
            "chatRoomId".to_string(),
            moqui_lib::object::Value::string(&request.chat_room_id),
        );
        parameters.insert("eventSeq".to_string(), moqui_lib::object::Value::I64(request.event_seq));
        let out = moqui_core::service::sync("org.moqui.chat.XmppServices.get#BridgeAttachmentUrls", &parameters)
            .map_err(|err| err.to_string())?;
        Ok(match out.get("urlList") {
            Some(moqui_lib::object::Value::List(urls)) => {
                urls.iter().filter_map(|url| url.as_str().map(str::to_string)).collect()
            }
            _ => Vec::new(),
        })
    }
}

impl ChatBridgeAdapter for XmppAdapter {
    fn name(&self) -> &str {
        "xmpp"
    }

    fn capabilities(&self, _bridge: &BridgeInfo) -> Capabilities {
        Capabilities {
            idempotent: false,
            encryption: Encryption::Transport,
            ..Capabilities::default()
        }
    }

    fn deliver(&self, _bridge: &BridgeInfo, request: &DeliveryRequest) -> DeliveryOutcome {
        if request.kind != DeliveryKind::Message {
            return DeliveryOutcome::Failed {
                reason_code: "bridgeUnsupported".to_string(),
                error: "XMPP federation carries messages only".to_string(),
            };
        }
        if !request.external_room_id.contains('/') {
            return self.deliver_room(request);
        }
        let Some((local, remote)) = request.external_room_id.split_once('/') else {
            return DeliveryOutcome::Failed {
                reason_code: "badMapping".to_string(),
                error: format!("{} is not local/remote", request.external_room_id),
            };
        };
        if jids::parse(remote).is_some_and(|remote| self.wire.is_blocked(&remote.domain)) {
            return DeliveryOutcome::Failed {
                reason_code: "domainBlocked".to_string(),
                error: "that server is blocked here".to_string(),
            };
        }
        let text = request.text.as_deref().unwrap_or("").trim();
        let links = match Self::file_links(request) {
            Ok(links) => links,
            Err(err) => {
                return DeliveryOutcome::Retry {
                    error: format!("the files' links: {err}"),
                    not_connected: false,
                }
            }
        };
        if text.is_empty() && links.is_empty() {
            return DeliveryOutcome::Failed {
                reason_code: "bridgeUnsupported".to_string(),
                error: "nothing XMPP carries: no text, and no file with a link".to_string(),
            };
        }
        let Some(s2s) = self.wire.ready() else {
            return DeliveryOutcome::Retry {
                error: "XMPP federation is off".to_string(),
                not_connected: true,
            };
        };
        // the text first, whose id the receipt answers, then each file as its own link
        let id = format!("moqui-{}", request.chat_bridge_delivery_id);
        let mut stanzas = Vec::new();
        if !text.is_empty() {
            stanzas.push(Self::message(&id, local, remote, text, false));
        }
        for (index, link) in links.iter().enumerate() {
            let file_id = if stanzas.is_empty() {
                id.clone()
            } else {
                format!("{id}-{index}")
            };
            stanzas.push(Self::message(&file_id, local, remote, link, true));
        }
        for stanza in stanzas {
            if let Err(err) = s2s.send(stanza) {
                return DeliveryOutcome::Retry {
                    error: err,
                    not_connected: false,
                };
            }
        }
        DeliveryOutcome::Accepted { remote_event_id: id }
    }

    fn fetch_media(&self, _bridge: &BridgeInfo, url: &str, max_bytes: u64) -> Result<FetchedMedia, String> {
        // another server's file store, named by a remote user: public addresses over https only, unless
        // s2s-allow-internal (a private federation, a test)
        let deny = !self.allow_internal;
        let response = moqui_lib::http::RestClient::new()
            .timeout(FETCH_TIMEOUT)
            .connect_timeout(Duration::from_secs(10))
            .max_response_bytes(max_bytes)
            .redirects(3, true)
            .deny_internal_addresses(deny)
            .https_only(deny)
            .get(url)
            .send(false)
            .map_err(|error| {
                if error.message().contains("larger than the limit") {
                    format!("the file is over {max_bytes} bytes")
                } else {
                    error.message().to_string()
                }
            })?;
        if response.status() != 200 {
            return Err(format!("the file's address answered {}", response.status()));
        }
        if u64::try_from(response.bytes().len()).unwrap_or(u64::MAX) > max_bytes {
            return Err(format!("the file is over {max_bytes} bytes"));
        }
        let content_type = response
            .response_headers()
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            .map(|(_, value)| value.clone());
        Ok(FetchedMedia {
            bytes: response.bytes().to_vec(),
            content_type,
        })
    }
}

/// Stanzas to other servers for the code below the host ([`moqui_core::comms::XmppLink`]).
struct HostLink {
    wire: Wire,
    router: Arc<HostRouter>,
}

fn parse(stanza_xml: &str) -> Result<Element, String> {
    stanza_xml
        .parse::<Element>()
        .map_err(|err| format!("the stanza is not well formed: {err}"))
}

impl XmppLink for HostLink {
    fn send(&self, stanza_xml: &str) -> Result<(), String> {
        let stanza = parse(stanza_xml)?;
        self.wire.send(stanza)
    }

    fn request(&self, iq_xml: &str, timeout: Duration) -> Result<String, String> {
        let iq = parse(iq_xml)?;
        let (id, to) = (attr(&iq, "id"), attr(&iq, "to").to_lowercase());
        if iq.name() != "iq" || !matches!(attr(&iq, "type").as_str(), "get" | "set") || id.is_empty() || to.is_empty() {
            return Err("a request is an iq of type get or set with an id and a 'to'".to_string());
        }
        let Wire::Streams(s2s) = &self.wire else {
            return Err(
                "an iq's answer does not come back through the edge node's queue: federate from this node to \
                        ask one"
                    .to_string(),
            );
        };
        let s2s = s2s.upgrade().ok_or_else(|| "XMPP federation stopped".to_string())?;
        let key = (to.clone(), id);
        let (answer, answered) = mpsc::channel();
        lock(&self.router.pending).insert(key.clone(), answer);
        if let Err(err) = s2s.send(iq) {
            lock(&self.router.pending).remove(&key);
            return Err(err);
        }
        answered.recv_timeout(timeout).map_err(|_| {
            lock(&self.router.pending).remove(&key);
            format!("no answer from {to} in {} s", timeout.as_secs())
        })
    }
}

/// The streams from trusted load balancers with no domain authenticated yet, half of the places of all: whoever opens many
/// through one leaves the others theirs, as the limit of one source does for those that come themselves.
const PROXIED_UNPROVEN: usize = super::MAX_CONNECTIONS / 2;

/// Accept other servers' streams on the s2s port until the node's stop (`accept`), each counted against its source
/// in `sources` and on the node (`held`), and one from a load balancer against [`PROXIED_UNPROVEN`] until a domain is
/// authenticated on it; then let the port go before `looping` says the loop has ended.
pub(crate) async fn accept_loop(
    listener: TcpListener,
    s2s: Arc<S2s>,
    factory: Weak<moqui_core::context::ExecutionContextFactory>,
    sources: super::Sources,
    held: Arc<Held>,
    mut accept: watch::Receiver<bool>,
    looping: HeldGuard,
) {
    let address = listener.local_addr().ok();
    let proxied_unproven = Arc::new(Semaphore::new(PROXIED_UNPROVEN));
    loop {
        let (stream, peer) = tokio::select! {
            () = super::stopped(&mut accept) => break,
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(err) => {
                    tracing::debug!("XMPP s2s accept failed: {err}");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
        };
        let proxied = super::is_proxy(&factory, peer.ip());
        let Some(admitted) = super::admit_from(&sources, peer.ip(), proxied) else {
            tracing::debug!("XMPP s2s: a stream from {peer} refused: too many are open from there or in all");
            continue;
        };
        let unproven = if proxied {
            let Ok(place) = Arc::clone(&proxied_unproven).try_acquire_owned() else {
                tracing::debug!(
                    "XMPP s2s: a stream from {peer} refused: too many through a balancer named no server yet"
                );
                continue;
            };
            Some(Box::new(place) as moqui_xmpp::s2s::stream::Unproven)
        } else {
            None
        };
        let _ = stream.set_nodelay(true);
        let s2s = Arc::clone(&s2s);
        let hold = held.hold_connection();
        tokio::spawn(async move {
            let _hold = hold;
            let source = if proxied { Source::Many } else { peer.ip().into() };
            moqui_xmpp::s2s::stream::accept_from(s2s, stream, peer, source, false, unproven).await;
            drop(admitted);
        });
    }
    drop(listener);
    drop(looping);
    if let Some(address) = address {
        tracing::info!("XMPP s2s port {address} stopped");
    }
}

#[cfg(test)]
#[path = "s2s_tests.rs"]
mod tests;
