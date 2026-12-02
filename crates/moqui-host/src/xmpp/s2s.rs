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

//! Federation (server to server, C3b; plans/JMP-Chat.md §4.2, J2b): the host's side of [`moqui_xmpp::s2s`]. A node of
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
//!   takes as the user does (J2c): stored in their conversation, passed to their sessions, or answered.
//! - **What goes out** of a conversation with a remote JID: the bridge `XMPP_FEDERATION`'s adapter, [`XmppAdapter`].
//! - **The link.** [`HostLink`] is installed as `moqui_core::comms::XmppLink` while the node federates, so the chat
//!   bridge adapters and the SIP engine send stanzas through it.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use moqui_core::comms::XmppLink;
use moqui_core::context::conf_env::switch_on;
use moqui_core::service::chat_bridge::{
    BridgeInfo, Capabilities, ChatBridgeAdapter, DeliveryKind, DeliveryOutcome, DeliveryRequest, Encryption,
};
use moqui_lib::sync::lock;
use moqui_xmpp::backend::{services, Backend, Caller};
use moqui_xmpp::minidom::Element;
use moqui_xmpp::s2s::cert::Tls;
use moqui_xmpp::s2s::resolve::{Resolver, Srv};
use moqui_xmpp::s2s::{Connecting, Connector, S2s, S2sConfig};
use moqui_xmpp::session::xml::{attr, stanza_error, E};
use moqui_xmpp::{jids, ns, Router, Server};
use rustls::client::ResolvesClientCert;
use rustls::pki_types::CertificateDer;
use rustls::sign::CertifiedKey;
use rustls::{RootCertStore, SignatureScheme};
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::watch;

use crate::held::{Held, HeldGuard};
use crate::tls::CertStore;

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
        let listen = match setting(PORT) {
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

/// Federation on one node: its [`S2s`], its router and the link it installed, and the s2s port's address while its
/// loop runs.
pub(crate) struct Federation {
    pub(crate) s2s: Arc<S2s>,
    router: Arc<HostRouter>,
    link: Arc<dyn XmppLink>,
    address: Mutex<Option<SocketAddr>>,
}

impl Federation {
    /// Federation for `domains` (the node's domain first, then its rooms' and uploads') by `bind`, its streams on
    /// `runtime`, its certificates from `runtime_dir`'s `cert`. The link is installed at once.
    ///
    /// # Errors
    ///
    /// Returns why it cannot start: the CA file does not read, or [`S2s::new`] refuses.
    pub(crate) fn start(
        runtime: &tokio::runtime::Handle,
        runtime_dir: &Path,
        domains: Vec<String>,
        bind: &S2sBind,
    ) -> Result<Federation, String> {
        let roots = Arc::new(roots(&bind.ca_file)?);
        let store = Arc::new(CertStore::new(runtime_dir.join("cert")));
        let primary = domains.first().cloned().unwrap_or_default();
        let client: Arc<dyn ResolvesClientCert> = Arc::new(DomainCert {
            store: Arc::clone(&store),
            domain: primary,
        });
        let tls = Tls::new(store, Some(client), roots);
        let router = Arc::new(HostRouter::new(primary_domain(&domains), runtime.clone()));
        let connector: Arc<dyn Connector> = Arc::new(GuardedConnector {
            allow_internal: bind.allow_internal,
        });
        let resolver: Arc<dyn Resolver> = Arc::new(HostResolver {
            hosts: bind.hosts.clone(),
            resolver: OnceLock::new(),
        });
        let s2s = {
            let _entered = runtime.enter();
            S2s::new(
                bind.config(domains),
                tls,
                Arc::clone(&router) as Arc<dyn Router>,
                resolver,
                connector,
            )?
        };
        router.attach(&s2s);
        let link: Arc<dyn XmppLink> = Arc::new(HostLink {
            s2s: Arc::downgrade(&s2s),
            router: Arc::clone(&router),
        });
        moqui_core::comms::install_xmpp_link(Arc::clone(&link));
        Ok(Federation {
            s2s,
            router,
            link,
            address: Mutex::new(None),
        })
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

    /// The adapter of the federation bridge, sending through these streams.
    pub(crate) fn adapter(&self) -> Arc<dyn ChatBridgeAdapter> {
        Arc::new(XmppAdapter {
            s2s: Arc::downgrade(&self.s2s),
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
        self.s2s.stop();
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
    domain: String,
}

impl ResolvesClientCert for DomainCert {
    fn resolve(&self, _root_hint_subjects: &[&[u8]], _sigschemes: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> {
        self.store.own_for(&self.domain)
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

fn primary_domain(domains: &[String]) -> String {
    domains
        .first()
        .map(|domain| domain.trim().to_lowercase())
        .unwrap_or_default()
}

/// Where stanzas from other servers go (in the client namespace, from an authenticated domain to one of ours).
pub(crate) struct HostRouter {
    /// The users' domain.
    domain: String,
    runtime: tokio::runtime::Handle,
    s2s: OnceLock<Weak<S2s>>,
    server: OnceLock<Weak<Server>>,
    backend: OnceLock<Arc<dyn Backend>>,
    pending: Mutex<Pending>,
}

impl HostRouter {
    /// A router for the users of `domain`, its service calls spawned on `runtime`.
    fn new(domain: String, runtime: tokio::runtime::Handle) -> HostRouter {
        HostRouter {
            domain,
            runtime,
            s2s: OnceLock::new(),
            server: OnceLock::new(),
            backend: OnceLock::new(),
            pending: Mutex::new(HashMap::new()),
        }
    }

    fn attach(&self, s2s: &Arc<S2s>) {
        let _ = self.s2s.set(Arc::downgrade(s2s));
    }

    fn reply(&self, stanza: Element) {
        let Some(s2s) = self.s2s.get().and_then(Weak::upgrade) else {
            return;
        };
        if let Err(err) = s2s.send(stanza) {
            tracing::debug!("XMPP s2s: a reply did not go: {err}");
        }
    }

    /// An iq to the server itself (no user): ping and its disco#info answered, anything else `service-unavailable`.
    fn server_iq(&self, iq: &Element) {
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
            return self.reply(result().build());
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
                    return self.reply(result().c(info).build());
                }
            }
        }
        self.reply(stanza_error(iq, "cancel", "service-unavailable", None));
    }
}

impl Router for HostRouter {
    fn route(&self, domain: &str, stanza: Element) {
        let kind = attr(&stanza, "type");
        if stanza.name() == "iq" && matches!(kind.as_str(), "result" | "error") {
            let key = (attr(&stanza, "from").to_lowercase(), attr(&stanza, "id"));
            if let Some(answer) = lock(&self.pending).remove(&key) {
                let _ = answer.send(String::from(&stanza));
            }
            return;
        }
        let to = jids::parse(&attr(&stanza, "to"));
        let to_server = to.as_ref().is_some_and(|to| to.node.is_none() && to.resource.is_none());
        if stanza.name() == "iq" && matches!(kind.as_str(), "get" | "set") {
            if to_server {
                return self.server_iq(&stanza);
            }
            // an iq to a user's client (a disco, Jingle) is not passed on yet
            return self.reply(stanza_error(&stanza, "cancel", "service-unavailable", None));
        }
        let user = to.filter(|to| to.domain == self.domain && to.node.is_some());
        let (Some(user), "message" | "presence") = (user, stanza.name()) else {
            // the rooms' are J2d's (plans/JMP-Chat.md §4.2)
            tracing::debug!(
                "XMPP s2s: a {} from {domain} to {} is not taken",
                stanza.name(),
                attr(&stanza, "to")
            );
            return;
        };
        self.to_user(domain, user, stanza);
    }
}

impl HostRouter {
    /// A message or presence from `domain` to the local `user`: `receive#RemoteStanza` decides (on a request worker),
    /// then it goes to the user's sessions, or an answer goes back.
    fn to_user(&self, domain: &str, user: jids::Address, stanza: Element) {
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
        let parameters = json!({
            "domain": domain, "from": attr(&stanza, "from"), "to": attr(&stanza, "to"), "username": jids::unescape_node(&node),
            "stanza": stanza.name(), "type": attr(&stanza, "type"), "id": attr(&stanza, "id"), "body": body,
            "receivedId": receipt,
        });
        let server = self.server.get().cloned();
        let s2s = self.s2s.get().cloned();
        self.runtime.spawn(async move {
            let client = std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
            let answer = match backend
                .call(Caller::Internal, client, services::RECEIVE_REMOTE, parameters)
                .await
            {
                Ok(answer) => answer,
                Err(err) => {
                    tracing::debug!("XMPP s2s: a stanza from {} was not taken: {err}", attr(&stanza, "from"));
                    return;
                }
            };
            let text = |field: &str| moqui_xmpp::backend::text(&answer, field);
            match text("outcome").as_str() {
                "route" => {
                    let Some(server) = server.and_then(|server| server.upgrade()) else {
                        return;
                    };
                    for entry in server.registry.sessions_of(&text("userId")) {
                        server
                            .registry
                            .send(&entry, moqui_xmpp::registry::Inbound::Stanza(stanza.clone()));
                    }
                }
                "reply" => {
                    let Some(s2s) = s2s.and_then(|s2s| s2s.upgrade()) else {
                        return;
                    };
                    if let Err(err) = s2s.send(presence_reply(&stanza, &text("reply"), &text("show"))) {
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
                answer = answer.c(moqui_xmpp::session::xml::text_el("show", ns::CLIENT, show));
            }
        }
    }
    answer.build()
}

/// The adapter of `XMPP_FEDERATION`: a message of a conversation with a remote JID goes to it from the user's bare JID
/// (the mapping's `externalRoomId`, `local/remote`), asking for a receipt (XEP-0184), whose answer marks the delivery.
/// Edits, deletes, reactions and files are not carried yet (J2d).
struct XmppAdapter {
    s2s: Weak<S2s>,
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
        let Some((local, remote)) = request.external_room_id.split_once('/') else {
            return DeliveryOutcome::Failed {
                reason_code: "badMapping".to_string(),
                error: format!("{} is not local/remote", request.external_room_id),
            };
        };
        let text = request.text.as_deref().unwrap_or("").trim();
        if text.is_empty() {
            return DeliveryOutcome::Failed {
                reason_code: "bridgeUnsupported".to_string(),
                error: "XMPP federation carries no files yet".to_string(),
            };
        }
        let Some(s2s) = self.s2s.upgrade() else {
            return DeliveryOutcome::Retry {
                error: "XMPP federation is off".to_string(),
                not_connected: true,
            };
        };
        let id = format!("moqui-{}", request.chat_bridge_delivery_id);
        let message = E::new("message", ns::CLIENT)
            .a("type", "chat")
            .a("id", id.clone())
            .a("from", local)
            .a("to", remote)
            .c(moqui_xmpp::session::xml::text_el("body", ns::CLIENT, text))
            .c(E::new("request", ns::RECEIPTS))
            .build();
        match s2s.send(message) {
            Ok(()) => DeliveryOutcome::Accepted { remote_event_id: id },
            Err(err) => DeliveryOutcome::Retry {
                error: err,
                not_connected: false,
            },
        }
    }
}

/// Stanzas to other servers for the code below the host ([`moqui_core::comms::XmppLink`]).
struct HostLink {
    s2s: Weak<S2s>,
    router: Arc<HostRouter>,
}

impl HostLink {
    fn s2s(&self) -> Result<Arc<S2s>, String> {
        self.s2s.upgrade().ok_or_else(|| "XMPP federation stopped".to_string())
    }
}

fn parse(stanza_xml: &str) -> Result<Element, String> {
    stanza_xml
        .parse::<Element>()
        .map_err(|err| format!("the stanza is not well formed: {err}"))
}

impl XmppLink for HostLink {
    fn send(&self, stanza_xml: &str) -> Result<(), String> {
        let stanza = parse(stanza_xml)?;
        self.s2s()?.send(stanza)
    }

    fn request(&self, iq_xml: &str, timeout: Duration) -> Result<String, String> {
        let iq = parse(iq_xml)?;
        let (id, to) = (attr(&iq, "id"), attr(&iq, "to").to_lowercase());
        if iq.name() != "iq" || !matches!(attr(&iq, "type").as_str(), "get" | "set") || id.is_empty() || to.is_empty() {
            return Err("a request is an iq of type get or set with an id and a 'to'".to_string());
        }
        let s2s = self.s2s()?;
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

/// Accept other servers' streams on the s2s port until the node's stop (`accept`), each counted against its source
/// in `sources` and on the node (`held`); then let the port go before `looping` says the loop has ended.
pub(crate) async fn accept_loop(
    listener: TcpListener,
    s2s: Arc<S2s>,
    sources: super::Sources,
    held: Arc<Held>,
    mut accept: watch::Receiver<bool>,
    looping: HeldGuard,
) {
    let address = listener.local_addr().ok();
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
        let Some(admitted) = super::admit(&sources, peer.ip()) else {
            tracing::debug!("XMPP s2s: a stream from {peer} refused: too many are open from there or in all");
            continue;
        };
        let _ = stream.set_nodelay(true);
        let s2s = Arc::clone(&s2s);
        let hold = held.hold_connection();
        tokio::spawn(async move {
            let _hold = hold;
            moqui_xmpp::s2s::stream::accept(s2s, stream, peer, false).await;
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
