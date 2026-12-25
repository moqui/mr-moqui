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

//! Server-to-server streams: federation, C3b (plans/archive/JMP-Chat.md §4.2; RFC 6120, XEP-0220, XEP-0185, XEP-0368). Like
//! the rest of the crate it knows no ExecutionContext: what arrives goes to a [`Router`], and what leaves comes
//! through [`crate::Outbound`], which [`S2s`] implements.
//!
//! - [`stream`] negotiates a stream each way: TLS always (STARTTLS or direct), then SASL EXTERNAL when the peer's
//!   certificate proves its domain and dialback when not; the RFC 6120 domain checks on each stanza; and the content
//!   namespace turned from `jabber:server` to `jabber:client` on the way in and back on the way out.
//! - [`dialback`] is XEP-0220 with XEP-0185 keys.
//! - [`cert`] is the TLS setup and the check of a peer's certificate for a domain.
//! - [`resolve`] finds a remote domain's servers by SRV, through the host's [`resolve::Resolver`].
//! - [`pool`] keeps one outbound stream per remote domain.
//! - [`limits`] is the rates (a domain's, a source's and all) and the block list.

pub mod cert;
pub mod dialback;
pub mod limits;
pub mod pool;
pub mod resolve;
pub mod stream;

#[cfg(test)]
mod tests;

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use minidom::Element;
use moqui_lib::sync::lock;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch};

use crate::conn::ByteStream;
use crate::session::xml::{attr, stanza_error};
use crate::{jids, Outbound, Place, Router};

/// The settings of federation (the `s2s-*` attributes of `xmpp-server`, which moqui-host reads).
#[derive(Debug, Clone)]
pub struct S2sConfig {
    /// The domains served here: the first is the one outbound streams are opened from, the others (the rooms and
    /// upload services) are authenticated on them by dialback as they are used.
    pub domains: Vec<String>,
    /// The key dialback keys are made with (`xmpp-server@dialback-secret`): the same on every node of a domain.
    pub dialback_secret: Vec<u8>,
    /// The longest stanza a remote server may send, in bytes.
    pub max_stanza_bytes: usize,
    /// The stanzas one remote domain may send a second (`s2s-rate`), and at once (`s2s-burst`); a source address, a
    /// parent domain and all together have multiples of them ([`limits`]).
    pub rate: f64,
    pub burst: f64,
    /// The most remote domains with an outbound stream at once (`s2s-max-domains`); [`pool`] shares them out.
    pub max_domains: usize,
    /// A stream with nothing on it this long is closed (`s2s-idle-seconds`).
    pub idle: Duration,
    /// How long an outbound stream may take to connect and authenticate, and a dialback key to be verified; a stanza
    /// that waited longer is returned `remote-server-timeout`.
    pub timeout: Duration,
    /// Only a peer whose certificate proves its domain is federated with (`s2s-require-valid-certs`): no dialback
    /// inbound, and no outbound stream to a server whose certificate does not prove the domain dialed.
    pub require_valid_certs: bool,
}

impl S2sConfig {
    /// The defaults for the domains served here (the first opens outbound streams).
    pub fn for_domains(domains: Vec<String>, dialback_secret: Vec<u8>) -> S2sConfig {
        S2sConfig {
            domains: domains.into_iter().map(|domain| domain.trim().to_lowercase()).collect(),
            dialback_secret,
            max_stanza_bytes: 256 * 1024,
            rate: 50.0,
            burst: 500.0,
            max_domains: 1000,
            idle: Duration::from_secs(600),
            timeout: Duration::from_secs(30),
            require_valid_certs: false,
        }
    }
}

/// A connection being opened ([`Connector::connect`]).
pub type Connecting<'a> = Pin<Box<dyn Future<Output = io::Result<Box<dyn ByteStream>>> + Send + 'a>>;

/// Opens a connection to a host and port (its A and AAAA records looked up as it does): plain TCP by
/// [`TcpConnector`]; the host may give one that keeps to public addresses.
pub trait Connector: Send + Sync {
    fn connect<'a>(&'a self, host: &'a str, port: u16) -> Connecting<'a>;
}

/// Connections over TCP.
pub struct TcpConnector;

impl Connector for TcpConnector {
    fn connect<'a>(&'a self, host: &'a str, port: u16) -> Connecting<'a> {
        Box::pin(async move {
            let stream = tokio::net::TcpStream::connect((host, port)).await?;
            let _ = stream.set_nodelay(true);
            let stream: Box<dyn ByteStream> = Box::new(stream);
            Ok(stream)
        })
    }
}

/// What the streams have done since the node started, for the host's status rows.
#[derive(Debug, Default)]
pub struct Counters {
    /// Inbound streams open now.
    pub inbound_open: AtomicUsize,
    /// Remote domains authenticated on inbound streams by their certificate (SASL EXTERNAL, or a dialback request
    /// the certificate already proves).
    pub inbound_by_cert: AtomicU64,
    /// Remote domains authenticated on inbound streams by asking their authoritative server (dialback).
    pub inbound_by_dialback: AtomicU64,
    /// Outbound streams authenticated by SASL EXTERNAL.
    pub outbound_external: AtomicU64,
    /// Our domains authenticated on outbound streams by dialback.
    pub outbound_dialback: AtomicU64,
    /// Inbound streams closed for a stream error of ours (a domain check, a limit, bad XML).
    pub refused: AtomicU64,
    /// Inbound stanzas that waited past a rate of their domain.
    pub rate_limited: AtomicU64,
}

impl Counters {
    pub(crate) fn add(counter: &AtomicU64) {
        counter.fetch_add(1, Ordering::Relaxed);
    }
}

/// The most stanzas of one remote domain that wait to be returned to their senders.
const RETURNED_OF_ONE: usize = pool::QUEUE / 4;

/// How many stanzas of each remote domain wait to be returned.
type Returning = Arc<std::sync::Mutex<std::collections::HashMap<String, usize>>>;

/// How often one domain's stanzas that were not returned to their senders are logged.
const UNRETURNED_LOG_EVERY: Duration = Duration::from_secs(300);
/// The domains whose stanzas were not returned that are kept to be logged one by one; the others are logged together.
const UNRETURNED_DOMAINS: usize = 1_000;

/// The stanzas whose senders were not told that they did not go, by domain (empty: of the domains past
/// [`UNRETURNED_DOMAINS`]): how many since the last log line, and when that was.
#[derive(Default)]
struct Unreturned(std::collections::HashMap<String, (u64, Option<Instant>)>);

impl Unreturned {
    /// Count one of `domain` at `now`; how many to log now, with this one.
    fn count(&mut self, domain: &str, now: Instant) -> Option<u64> {
        let due = |logged: &Option<Instant>| {
            logged.is_none_or(|at| now.saturating_duration_since(at) >= UNRETURNED_LOG_EVERY)
        };
        if self.0.len() >= UNRETURNED_DOMAINS && !self.0.contains_key(domain) {
            self.0.retain(|_, (count, logged)| *count > 0 || !due(logged));
        }
        let known = self.0.len() < UNRETURNED_DOMAINS || self.0.contains_key(domain);
        let (count, logged) = self.0.entry(if known { domain } else { "" }.to_string()).or_default();
        *count += 1;
        due(logged).then(|| {
            *logged = Some(now);
            std::mem::take(count)
        })
    }
}

/// Federation on one node: the settings, the TLS, the outbound streams and the limits every stream shares.
pub struct S2s {
    config: S2sConfig,
    /// The domains served now: `config`'s at the start, changed by [`S2s::set_domains`] (an edge node's pairings).
    domains: std::sync::RwLock<Vec<String>>,
    tls: cert::Tls,
    router: Arc<dyn Router>,
    /// The errors of stanzas that could not go, on their way to the router ([`hand_back`]).
    returned: mpsc::Sender<(String, Element)>,
    returning: Returning,
    unreturned: std::sync::Mutex<Unreturned>,
    resolver: Arc<dyn resolve::Resolver>,
    connector: Arc<dyn Connector>,
    pub limits: limits::Limits,
    pool: pool::Pool,
    pub counters: Counters,
    stopping: watch::Sender<bool>,
    /// Where outbound streams run: [`Outbound::send`] may be called from a thread outside the runtime.
    runtime: Handle,
}

impl S2s {
    /// Federation for `config`'s domains, started from within the Tokio runtime its streams run on.
    pub fn new(
        mut config: S2sConfig,
        tls: cert::Tls,
        router: Arc<dyn Router>,
        resolver: Arc<dyn resolve::Resolver>,
        connector: Arc<dyn Connector>,
    ) -> Result<Arc<S2s>, String> {
        if config.domains.is_empty() {
            return Err("federation needs a domain".to_string());
        }
        if config.dialback_secret.is_empty() {
            // a key of this process: its own dialback keys verify, but no other node's of the domain, nor after a restart
            tracing::warn!(
                "XMPP s2s: no dialback secret; this process makes its own, so dialback keys another node of the domain made do not verify here"
            );
            let mut secret = vec![0_u8; 32];
            getrandom::fill(&mut secret).map_err(|err| format!("no random dialback secret: {err}"))?;
            config.dialback_secret = secret;
        }
        let runtime =
            Handle::try_current().map_err(|err| format!("federation starts within a Tokio runtime: {err}"))?;
        let (returned, to_return) = mpsc::channel(pool::QUEUE);
        let returning = Returning::default();
        runtime.spawn(hand_back(to_return, Arc::clone(&returning), Arc::clone(&router)));
        Ok(Arc::new(S2s {
            limits: limits::Limits::new(config.rate, config.burst),
            domains: std::sync::RwLock::new(config.domains.clone()),
            config,
            tls,
            router,
            returned,
            returning,
            unreturned: std::sync::Mutex::default(),
            resolver,
            connector,
            pool: pool::Pool::default(),
            counters: Counters::default(),
            stopping: watch::Sender::new(false),
            runtime,
        }))
    }

    pub fn config(&self) -> &S2sConfig {
        &self.config
    }

    /// The domain outbound streams are opened from: the first served.
    pub fn primary(&self) -> String {
        self.domains
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .first()
            .cloned()
            .unwrap_or_default()
    }

    /// Whether `domain` is served here.
    pub fn is_local(&self, domain: &str) -> bool {
        self.domains
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|local| local == domain)
    }

    /// The domains served now, the first the one outbound streams are opened from.
    pub fn domains(&self) -> Vec<String> {
        self.domains
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Serve `domains` from now on, the first opening outbound streams (an edge node's pairings, as they come and go):
    /// a stream already authenticated for a domain no longer served refuses its next stanza for it, as a stanza to a
    /// domain not ours. An empty list keeps the domains served.
    pub fn set_domains(&self, domains: Vec<String>) {
        let domains: Vec<String> = domains
            .into_iter()
            .map(|domain| domain.trim().to_lowercase())
            .filter(|domain| !domain.is_empty())
            .collect();
        if domains.is_empty() {
            return;
        }
        *self.domains.write().unwrap_or_else(std::sync::PoisonError::into_inner) = domains;
    }

    /// Whether `domain` has an outbound stream, open or opening.
    pub fn reaches(&self, domain: &str) -> bool {
        self.pool.has(domain)
    }

    /// The remote domains with an outbound stream (open or opening), sorted.
    pub fn outbound_domains(&self) -> Vec<String> {
        self.pool.domains()
    }

    /// Close every stream, inbound and outbound, with `system-shutdown`; a stream that starts after this ends at once.
    pub fn stop(&self) {
        self.stopping.send_replace(true);
    }

    pub(crate) fn stopping(&self) -> watch::Receiver<bool> {
        self.stopping.subscribe()
    }

    /// Send a stanza in the client namespace to the remote domain of its `to`, from one of ours: over that domain's
    /// stream, opened when there is none, and returned to its sender as an error when it cannot go.
    pub fn send(self: &Arc<S2s>, stanza: Element) -> Result<(), String> {
        let Some(to) = jids::parse(&attr(&stanza, "to")) else {
            return Err("a stanza for another server needs a 'to' JID".to_string());
        };
        let Some(from) = jids::parse(&attr(&stanza, "from")) else {
            return Err("a stanza for another server needs a 'from' JID".to_string());
        };
        if !self.is_local(&from.domain) {
            return Err(format!("{} is not a domain of this server", from.domain));
        }
        if self.is_local(&to.domain) {
            return Err(format!("{} is a domain of this server", to.domain));
        }
        if self.limits.is_blocked_for(&from.domain, &to.domain) {
            return Err(format!("{} is blocked", to.domain));
        }
        self.pool
            .submit(self, &to.domain, pool::Cmd::Stanza(pool::Queued::new(stanza)))
    }

    /// Ask `originating`'s authoritative server whether `key` is its dialback key for our `receiving` domain and the
    /// stream `stream_id` (XEP-0220 §2.1.2) that `source` opened: false when it says not, does not answer within the
    /// timeout, or cannot be asked now.
    pub(crate) async fn verify_key(
        self: &Arc<S2s>,
        source: std::net::IpAddr,
        receiving: &str,
        originating: &str,
        stream_id: &str,
        key: &str,
    ) -> bool {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let verify = pool::Cmd::Verify {
            from: receiving.to_string(),
            id: stream_id.to_string(),
            key: key.to_string(),
            source,
            reply,
        };
        if let Err(err) = self.pool.submit(self, originating, verify) {
            tracing::debug!("XMPP s2s: the dialback key of {originating} cannot be verified: {err}");
            return false;
        }
        matches!(tokio::time::timeout(self.config.timeout, answer).await, Ok(Ok(true)))
    }

    /// Hand a stanza from `domain`, in the client namespace, to the router.
    pub(crate) fn deliver(&self, domain: &str, stanza: Element, place: Place) {
        self.router.route(domain, stanza, place);
    }

    /// Return `stanza`, which could not go to `domain`, to its sender as a stanza error (RFC 6120 §8.3.3), unless it
    /// is an error or a result itself, or a presence, whose sender nobody tells: an iq's error to the request that waits
    /// for it at once, a message's in its turn ([`hand_back`]), one domain's in at most [`RETURNED_OF_ONE`] places; past
    /// those the sender is not told, which the log says.
    pub(crate) fn bounce(&self, domain: &str, stanza: &Element, condition: &str) {
        let kind = attr(stanza, "type");
        if kind == "error" || stanza.name() == "presence" || (stanza.name() == "iq" && kind == "result") {
            return;
        }
        let wait = if condition == "remote-server-timeout" {
            "wait"
        } else {
            "cancel"
        };
        let error = stanza_error(stanza, wait, condition, None);
        if stanza.name() == "iq" {
            return self.deliver(domain, error, Place::default());
        }
        let waiting = {
            let mut of_domains = lock(&self.returning);
            let waiting = of_domains.entry(domain.to_string()).or_default();
            let has_place = *waiting < RETURNED_OF_ONE && self.returned.try_send((domain.to_string(), error)).is_ok();
            *waiting += usize::from(has_place);
            if *waiting == 0 {
                of_domains.remove(domain);
            }
            has_place
        };
        if !waiting {
            let count = lock(&self.unreturned).count(domain, Instant::now());
            if let Some(count) = count {
                tracing::warn!(
                    "XMPP s2s: {domain} is not reached and too many stanzas come back: the senders of {count} to it are not \
                     told (logged at most every {} minutes for a server)",
                    UNRETURNED_LOG_EVERY.as_secs() / 60
                );
            }
        }
    }
}

/// Hand the errors of stanzas that could not go to `router`, one after another and each in a [`Place`] as another
/// server's stanza is, so that a server that fails with many stanzas waiting takes no more of the router's work than one
/// that sends; until the last holder of federation goes.
async fn hand_back(mut returned: mpsc::Receiver<(String, Element)>, returning: Returning, router: Arc<dyn Router>) {
    while let Some((domain, error)) = returned.recv().await {
        let place = router.place().await;
        {
            let mut of_domains = lock(&returning);
            if let Some(waiting) = of_domains.get_mut(&domain) {
                *waiting -= 1;
                if *waiting == 0 {
                    of_domains.remove(&domain);
                }
            }
        }
        router.route(&domain, error, place);
    }
}

/// Federation as the server's [`Outbound`]: stanzas for other servers leave through [`S2s::send`].
impl Outbound for Arc<S2s> {
    fn send(&self, stanza: Element) -> Result<(), String> {
        S2s::send(self, stanza)
    }

    fn reaches(&self, domain: &str) -> bool {
        S2s::reaches(self, domain)
    }
}
