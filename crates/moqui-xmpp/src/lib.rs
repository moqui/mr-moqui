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

//! XMPP for local users (plans/archive/Comms-Framework.md §4.3 "XMPP server (C3)", C3a; docs/interfaces/XMPP.md).
//!
//! - [`framing`] reads a client's stream (TCP: one XML document with a stanza per child; WebSocket, RFC 7395: one
//!   element per frame) into [`minidom::Element`]s, and writes them.
//! - [`scram`] and [`fast`] are the sign-in mechanisms: SCRAM-SHA-256 with and without tls-exporter channel binding
//!   (RFC 5802, RFC 7677, RFC 9266, XEP-0440), and FAST tokens (XEP-0484).
//! - [`session`] is one client's stream: features, SASL and SASL2 (XEP-0388) with Bind 2 (XEP-0386), stream management
//!   (XEP-0198), and the stanzas, which it maps onto Moqui chat through a [`backend::Backend`] by service name.
//! - [`registry`] holds this node's sessions by user, routes the notification bus's chat pushes to them, and keeps a
//!   detached session for resumption.
//! - [`conn`] runs a session over a TCP connection (STARTTLS or direct TLS) or WebSocket frames.
//! - [`s2s`] is federation (C3b): streams to and from other servers, which leave through [`Outbound`] and arrive at a
//!   [`Router`].
//!
//! What is advertised is one list ([`features`]), so service discovery and the docs' XEP-0479 claims cannot drift
//! apart from what the session answers.

// hemp: framework:interface/ChatFederation
/// The element type stanzas are, for the host's federation code (moqui-host links no XML crate of its own).
pub use minidom;

pub mod backend;
pub mod client;
pub mod commands;
pub mod conn;
pub mod fast;
pub mod features;
pub mod framing;
pub mod jids;
pub mod jingle;
pub mod ns;
pub mod registry;
pub mod s2s;
pub mod scram;
pub mod session;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use moqui_lib::source_guard::{GuardPolicy, SourceGuard};
use moqui_lib::sync::lock;
use tokio::sync::watch;

/// The settings of the server, from the host's properties.
#[derive(Debug, Clone)]
pub struct Config {
    /// The domain of user JIDs, `user@domain` (`xmpp-server@domain`).
    pub domain: String,
    /// The MUC service, `rooms.<domain>` by default.
    pub rooms_domain: String,
    /// The HTTP upload service (XEP-0363), `upload.<domain>` by default.
    pub upload_domain: String,
    /// The HTTPS base of upload slots, such as `https://chat.example.com` (no trailing slash).
    pub upload_base_url: String,
    /// The largest upload, in bytes.
    pub upload_max_bytes: u64,
    /// How long a detached session waits for resumption.
    pub resume_timeout: Duration,
    /// The longest stanza a client may send, in bytes.
    pub max_stanza_bytes: usize,
    /// How long a FAST token lasts.
    pub fast_token_lifetime: Duration,
    /// The version answered to XEP-0092 software version queries; empty answers none, as the host leaves it: any user of a
    /// federated server may ask (OWASP ASVS 13.4.6).
    pub software_version: String,
    /// Whether external services (XEP-0215) hand out TURN credentials (`xmpp-server@turn-enabled`, off by default). While off,
    /// the feature is not advertised and a request is answered with no services.
    pub turn_enabled: bool,
    /// The key the SCRAM salts of unknown users are derived from (`xmpp-server@scram-decoy-key`), so they stay the same across
    /// restarts and nodes; empty uses a random key of this process.
    pub decoy_key: Vec<u8>,
    /// The stanzas one user may route to another's sessions a second (`xmpp-server@routed-rate`), and at once
    /// (`xmpp-server@routed-burst`) (SEC-COM-19).
    pub routed_rate: f64,
    pub routed_burst: f64,
    /// Federation is on (an [`Outbound`] that sends): a JID of another server is a [`session`] target, not refused
    /// `remote-server-not-found` (plans/archive/JMP-Chat.md §4.2, J2c).
    pub federation: bool,
}

impl Config {
    /// The defaults for `domain`: rooms and upload as subdomains, and an upload base on the domain over HTTPS.
    pub fn for_domain(domain: &str) -> Config {
        let domain = domain.trim().to_lowercase();
        Config {
            rooms_domain: format!("rooms.{domain}"),
            upload_domain: format!("upload.{domain}"),
            upload_base_url: format!("https://{domain}"),
            upload_max_bytes: 20 * 1024 * 1024,
            resume_timeout: Duration::from_secs(300),
            max_stanza_bytes: 256 * 1024,
            fast_token_lifetime: Duration::from_secs(14 * 24 * 3600),
            software_version: String::new(),
            turn_enabled: false,
            decoy_key: Vec::new(),
            routed_rate: registry::ROUTED_RATE,
            routed_burst: registry::ROUTED_BURST,
            federation: false,
            domain,
        }
    }
}

/// The failed sign-ins by source address, which the servers of one node share ([`Server::sharing_guard`]).
#[derive(Clone)]
pub struct SignInGuard(Arc<Mutex<SourceGuard>>);

/// What every session of the server shares.
pub struct Server {
    /// The settings each session takes as it starts and keeps ([`Server::config`]), which [`Server::apply`] replaces.
    config: Mutex<Arc<Config>>,
    pub backend: Arc<dyn backend::Backend>,
    pub registry: registry::Registry,
    /// Failed sign-ins per source address (moqui-lib's guard, as the SIP engine counts failed digests). An account is
    /// never locked by them. The host shares one with each server it starts ([`Server::sharing_guard`]), so a source
    /// blocked before a new start stays blocked.
    guard: SignInGuard,
    /// Stanzas to other servers (push notifications to app servers).
    pub outbound: Box<dyn Outbound>,
    /// Turns true when its sessions are to end ([`Server::stop_sessions`]).
    stopping: watch::Sender<bool>,
}

impl Server {
    pub fn new(config: Config, backend: Arc<dyn backend::Backend>) -> Arc<Server> {
        Server::with_outbound(config, backend, Box::new(NoFederation))
    }

    pub fn with_outbound(
        config: Config,
        backend: Arc<dyn backend::Backend>,
        outbound: Box<dyn Outbound>,
    ) -> Arc<Server> {
        Server::built(config, backend, outbound, Server::new_guard())
    }

    /// A server whose failed sign-ins are counted in `guard`, which an earlier server of the same node counted in too
    /// (plans/archive/Runtime-Config.md RC8: a new start for another domain or port blocks the sources the last one blocked).
    pub fn sharing_guard(config: Config, backend: Arc<dyn backend::Backend>, guard: SignInGuard) -> Arc<Server> {
        Server::built(config, backend, Box::new(NoFederation), guard)
    }

    /// A server whose stanzas for other servers leave through `outbound` (federation, [`s2s::S2s`]) and whose failed
    /// sign-ins are counted in `guard`, as [`Server::sharing_guard`]'s are.
    pub fn with_outbound_and_guard(
        config: Config,
        backend: Arc<dyn backend::Backend>,
        outbound: Box<dyn Outbound>,
        guard: SignInGuard,
    ) -> Arc<Server> {
        Server::built(config, backend, outbound, guard)
    }

    /// A guard of failed sign-ins with the server's policy, for [`Server::sharing_guard`].
    pub fn new_guard() -> SignInGuard {
        SignInGuard(Arc::new(Mutex::new(SourceGuard::new(GuardPolicy::default()))))
    }

    fn built(
        config: Config,
        backend: Arc<dyn backend::Backend>,
        outbound: Box<dyn Outbound>,
        guard: SignInGuard,
    ) -> Arc<Server> {
        let registry = registry::Registry::with_limits(config.routed_rate, config.routed_burst);
        Arc::new(Server {
            config: Mutex::new(Arc::new(config)),
            backend,
            registry,
            guard,
            outbound,
            stopping: watch::Sender::new(false),
        })
    }

    /// The settings now: a session takes them as it starts and keeps them to its end.
    pub fn config(&self) -> Arc<Config> {
        Arc::clone(&lock(&self.config))
    }

    /// Take new settings while the server runs (plans/archive/Runtime-Config.md RC8): each session that starts after this reads
    /// them, and each stanza routed between sessions the new limits. Its domain and its rooms' and uploads' domains are
    /// what its sessions' addresses are made of, so they stay as they are: another domain is another server.
    pub fn apply(&self, mut config: Config) {
        let mut current = lock(&self.config);
        config.domain.clone_from(&current.domain);
        config.rooms_domain.clone_from(&current.rooms_domain);
        config.upload_domain.clone_from(&current.upload_domain);
        self.registry.set_limits(config.routed_rate, config.routed_burst);
        *current = Arc::new(config);
    }

    /// End every session of the server, over whatever it came and wherever it runs: each one's stream is closed with a
    /// `system-shutdown` stream error (RFC 6120 §4.9.3.20) and it ends as a closed stream does, and a session waiting
    /// for its resumption ends too. A session that starts after this ends at once.
    pub fn stop_sessions(&self) {
        self.stopping.send_replace(true);
    }

    /// Whether [`Server::stop_sessions`] was called.
    pub fn is_stopping(&self) -> bool {
        *self.stopping.borrow()
    }

    /// What turns true when [`Server::stop_sessions`] is called: a connection the host holds for the server before or
    /// beside a session (a handshake, an all-in-one node's domain sniff, a stream it pipes to a paired node) ends on it
    /// too.
    pub fn stopping(&self) -> watch::Receiver<bool> {
        self.stopping.subscribe()
    }
}

/// Where a stanza for another server goes, in the client namespace: [`s2s::S2s`] when federation is on, else
/// [`NoFederation`].
pub trait Outbound: Send + Sync {
    fn send(&self, stanza: minidom::Element) -> Result<(), String>;

    /// Whether `domain` is reached without a new connection: its stream is open, or no stream is opened for it here.
    fn reaches(&self, _domain: &str) -> bool {
        true
    }
}

/// No federation: a stanza for another server is not sent.
pub struct NoFederation;

impl Outbound for NoFederation {
    fn send(&self, _stanza: minidom::Element) -> Result<(), String> {
        Err("server-to-server (federation, C3b) is off".to_string())
    }
}

/// Where stanzas from other servers go (federation, [`s2s`]): each stanza of an authenticated inbound stream, and
/// the error returned for a stanza of ours that could not be sent, in the client namespace with the remote domain it
/// came from. It is called on the stream's task, so it hands the stanza on rather than waiting.
pub trait Router: Send + Sync {
    /// Hand on `stanza` from `domain`; `place` is kept until its work has ended.
    fn route(&self, domain: &str, stanza: minidom::Element, place: Place);

    /// Wait for a [`Place`] in the router's work for one more stanza. An inbound stream asks before it hands one on,
    /// and reads nothing more until it has it, so what other servers send waits at their end while the work is full.
    /// A router that keeps no count has always one.
    fn place(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = Place> + Send + '_>> {
        Box::pin(async { Place::default() })
    }
}

/// A stanza's place in the work of a [`Router`] that bounds it, given back when dropped; the default is none (a stanza
/// that is not counted: an iq's answer).
#[derive(Default)]
pub struct Place {
    _held: Option<tokio::sync::OwnedSemaphorePermit>,
}

impl Place {
    /// The next free place of `places`, waited for.
    pub async fn of(places: &std::sync::Arc<tokio::sync::Semaphore>) -> Place {
        Place {
            _held: std::sync::Arc::clone(places).acquire_owned().await.ok(),
        }
    }

    /// A place of `places` when one is free now.
    pub fn try_of(places: &std::sync::Arc<tokio::sync::Semaphore>) -> Option<Place> {
        let held = std::sync::Arc::clone(places).try_acquire_owned().ok()?;
        Some(Place { _held: Some(held) })
    }
}
