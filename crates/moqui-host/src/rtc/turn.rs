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

//! The embedded TURN server's sockets (plans/archive/Comms-Framework.md §6.5, W4; docs/interfaces/TURN.md), a listener of
//! its own beside call media (plans/archive/Runtime-Config.md RC8): UDP and TCP on `media-server/turn-server@port`, TLS on
//! `media-server/turn-server@tls-port` and on 443 of `media-server/turn-server@tls443-host` (an address of its own, since
//! the HTTPS listener does not share its port), while `media-server/turn-server@enabled` is true and call media runs,
//! each transport off while its setting is empty, and the UDP relay sockets in `media-server/turn-server@relay-ports`.
//! One thread owns the [`Turn`] and the UDP sockets, and waits on its bounded input queue when there is nothing to do;
//! the TCP and TLS listeners and each of their connections are tasks on the edge runtime ([`crate::edge::handle`]),
//! which read a stream a message at a time for the server and write back what it sends. TLS uses the host's
//! certificates (`runtime/cert`).
//!
//! What a server is started for ([`TurnBind`]: its listeners, the addresses it relays from and reports, its realm and
//! secret) is fixed for its life; the relay peers, the allocation and bandwidth caps and this host's own addresses apply
//! in place ([`TurnLive`], [`TurnNode::apply`]). Each listener opens on its own ([`TurnNode::open_missing`]): one that does
//! not is named and opened later on the same server, its allocations left alone.
//!
//! The TCP and TLS connections are bounded ([`StreamLimits`], plans/archive/High-Level-Review.md HL-031): at most
//! `max_connections` at once and `per_source` from one source (an IPv6 /64 is one); one must send a whole message
//! (after its TLS handshake) within `handshake`, have a relay allocated, which its credential is proven for, within
//! `allocate`, and hold one of the `max_unproven` places until then, `unproven_per_source` of them from one source; and
//! one with nothing read or written for `idle` is closed; and what
//! waits to be written to a client is at most `max_queued` messages, past which the client is not reading and its
//! connection is closed (its allocations end with it, as on any close). A client that sends faster than the server
//! takes its messages waits on its own connection, since the server's queue is bounded. A task never blocks: a write
//! that does not finish in [`WRITE_TIMEOUT`] closes its connection. [`TurnNode::shut`] (and dropping the node) closes
//! every listener, connection and relay, which ends the allocations. The media node revokes a leg's credential when the
//! leg leaves ([`TurnNode::revoke`]). On a node that takes links the active pairings are handed in as they change
//! ([`TurnNode::follow_pairings`], E16): a local node's legs are signed with its pairing's own secret, which ends with
//! the pairing.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use moqui_lib::source_guard::{SourceSlot, SourceSlots};
use moqui_lib::sync::lock;
use moqui_rtc::turn::{frame_len, Turn, TurnConfig, TurnOutput};
use moqui_rtc::Proto;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio_rustls::TlsAcceptor;

/// The most bytes a stream may buffer without a whole message.
const MAX_STREAM_BUFFER: usize = 64 * 1024;

/// The messages from the TCP and TLS connections waiting for the server's thread.
const MAX_INPUT: usize = 4_096;

/// How often the server's thread reads its UDP sockets while it has nothing else to do, and how often a connection
/// tries a full input queue again.
const POLL_UDP: Duration = Duration::from_millis(1);

/// The longest the server's thread waits on its queue with no UDP socket open, so it sees a stop.
const MAX_WAIT: Duration = Duration::from_millis(50);

/// How long a write to a client may take before its connection is closed.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// The TURN settings' selectors.
pub(crate) const ENABLED: &str = "media-server/turn-server@enabled";
pub(crate) const PORT: &str = "media-server/turn-server@port";
pub(crate) const TLS_PORT: &str = "media-server/turn-server@tls-port";
pub(crate) const TLS443_HOST: &str = "media-server/turn-server@tls443-host";
pub(crate) const SECRET: &str = "media-server/turn-server@auth-secret";

/// The bounds of the TCP and TLS client connections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StreamLimits {
    /// Connections at once, over every TCP and TLS listener.
    pub max_connections: usize,
    /// Of `max_connections`, those from one source.
    pub per_source: usize,
    /// How long a connection has to send its first whole message, its TLS handshake included.
    pub handshake: Duration,
    /// How long a connection has, from its open, until the server allocates it a relay.
    pub allocate: Duration,
    /// Of `max_connections`, those with no relay allocated yet, and those of them from one source.
    pub max_unproven: usize,
    pub unproven_per_source: usize,
    /// How long a connection may go with nothing read or written.
    pub idle: Duration,
    /// The messages waiting to be written to one client; one more closes its connection.
    pub max_queued: usize,
}

impl Default for StreamLimits {
    fn default() -> Self {
        StreamLimits {
            max_connections: 512,
            per_source: 16,
            handshake: Duration::from_secs(10),
            // the TLS handshake and four messages, on a slow network
            allocate: Duration::from_secs(20),
            max_unproven: 256,
            unproven_per_source: 10,
            // an allocation is refreshed within its 10-minute lifetime, and media keeps a busy one going
            idle: Duration::from_secs(10 * 60),
            max_queued: 512,
        }
    }
}

/// What a TURN server is started for (plans/archive/Runtime-Config.md RC8): its listeners, the address it relays from, its
/// realm (the public host) and its secret, which each username it takes is checked with for its life. A change of any
/// starts a new server. The public host is compared as written, never as a lookup resolves it: the address a server
/// reports its relays at is looked up as it starts ([`public_ip_of`]), so a name that resolves to another address at
/// the next pass, or not at all for a moment, does not start a new server.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct TurnBind {
    pub bind: IpAddr,
    pub port: Option<u16>,
    pub tls_port: Option<u16>,
    pub tls443: Option<IpAddr>,
    pub public_host: String,
    pub relay_ports: (u16, u16),
    /// `media-server/turn-server@auth-secret`, never shown.
    pub secret: Vec<u8>,
    /// A node that takes links: its paired nodes' usernames name their pairings (E16).
    pub pairings: bool,
    pub limits: StreamLimits,
}

impl std::fmt::Debug for TurnBind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TurnBind")
            .field("bind", &self.bind)
            .field("port", &self.port)
            .field("tls_port", &self.tls_port)
            .field("tls443", &self.tls443)
            .field("public_host", &self.public_host)
            .field("relay_ports", &self.relay_ports)
            .field("pairings", &self.pairings)
            .finish_non_exhaustive()
    }
}

/// What a running TURN server takes in place (plans/archive/Runtime-Config.md RC8): the relay peers (the media node's media
/// port and `media-server/turn-server@allowed-peers`) and the caps for new permissions and allocations, and this host's
/// own addresses from the settings (SEC-COM-18); and the settings that are not what they should be, each named, the
/// others in force.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TurnLive {
    pub allowed_peers: Vec<SocketAddr>,
    pub max_allocations: usize,
    pub max_kbps: u64,
    pub own_configured: Vec<IpAddr>,
    /// Call media's public address: the address a server reports its relays at while its public host is a name that
    /// does not resolve as it starts.
    pub fallback_ip: IpAddr,
    pub problems: Vec<String>,
}

/// How often the TURN server reads the host's interface addresses again (SEC-COM-18).
const OWN_ADDRESSES_EVERY: Duration = Duration::from_secs(5 * 60);

/// A port setting: none while empty, else its number, or a problem named in `problems` and none.
fn port(text: &str, name: &str, problems: &mut Vec<String>) -> Option<u16> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    match text.parse() {
        Ok(port) => Some(port),
        Err(_) => {
            problems.push(format!("{name} {text} is not a port, so it stays closed"));
            None
        }
    }
}

/// This host's own addresses from the settings, which an XMPP user's TURN credential never relays to (SEC-COM-18):
/// `known` (the TURN and media public addresses), and the SIP and the webroot's public addresses when they are
/// addresses. [`with_interfaces`] adds the host's interfaces'.
fn configured_addresses(property: &dyn Fn(&str) -> String, known: &[IpAddr]) -> Vec<IpAddr> {
    let mut own: Vec<IpAddr> = known.to_vec();
    for name in ["sip-server@public-address", "webapp-list/webapp[webroot]@http-host"] {
        if let Ok(ip) = property(name).trim().parse::<IpAddr>() {
            own.push(ip);
        }
    }
    own
}

/// `configured` and every address of the host's interfaces as they are now, the unspecified ones left out. The TURN
/// server refuses the /64 of each IPv6 one ([`moqui_rtc::turn::TurnConfig::own_addresses`]).
fn with_interfaces(configured: &[IpAddr]) -> Vec<IpAddr> {
    let mut own = configured.to_vec();
    match if_addrs::get_if_addrs() {
        Ok(interfaces) => own.extend(interfaces.iter().map(if_addrs::Interface::ip)),
        Err(err) => tracing::warn!("TURN: the host's interface addresses were not read: {err}"),
    }
    own.retain(|ip| !ip.is_unspecified());
    own.sort_unstable();
    own.dedup();
    own
}

/// The TURN settings from `property` (a selector's value), with call media bound at `media_bind` and reached at
/// `media_public`; None while `media-server/turn-server@enabled` is not true. A port or relay peer that is not one is
/// named among the in-place settings' problems and left out, the others in force.
///
/// # Errors
///
/// Why it cannot start: no port, TLS port or TLS-on-443 address that is one (all empty, or none valid), a host or relay
/// range that does not parse, or no secret.
pub(crate) fn settings(
    property: &dyn Fn(&str) -> String,
    media_bind: SocketAddr,
    media_public: SocketAddr,
) -> Result<Option<(TurnBind, TurnLive)>, String> {
    if !moqui_core::context::conf_env::switch_on(&property(ENABLED)) {
        return Ok(None);
    }
    let mut problems = Vec::new();
    let udp = port(&property(PORT), PORT, &mut problems);
    let tls_port = port(&property(TLS_PORT), TLS_PORT, &mut problems);
    let tls443 = property(TLS443_HOST);
    let tls443 = tls443.trim();
    let tls443: Option<IpAddr> = if tls443.is_empty() {
        None
    } else if let Ok(ip) = tls443.parse() {
        Some(ip)
    } else {
        problems.push(format!("{TLS443_HOST} {tls443} is not an address, so 443 stays closed"));
        None
    };
    if udp.is_none() && tls_port.is_none() && tls443.is_none() {
        return Err(if problems.is_empty() {
            format!("{ENABLED} is true but its port, tls-port and tls443-host are all empty")
        } else {
            format!("no TURN port is one: {}", problems.join("; "))
        });
    }
    let bind = property("media-server/turn-server@host");
    let bind = if bind.trim().is_empty() {
        media_bind.ip()
    } else {
        bind.trim()
            .parse()
            .map_err(|_| format!("media-server/turn-server@host {} is not an address", bind.trim()))?
    };
    let public_host = property("media-server/turn-server@public-host");
    let public_host = if public_host.trim().is_empty() {
        media_public.ip().to_string()
    } else {
        public_host.trim().to_string()
    };
    // an address as written; a name is looked up only as a server starts, never at each pass
    let written_ip = public_host.parse::<IpAddr>().ok();
    let range = property("media-server/turn-server@relay-ports");
    let range = if range.trim().is_empty() {
        "49152-65535".to_string()
    } else {
        range.trim().to_string()
    };
    let (low, high) = range
        .split_once('-')
        .ok_or_else(|| format!("media-server/turn-server@relay-ports {range} is not a range low-high"))?;
    let relay_ports: (u16, u16) = (
        low.trim()
            .parse()
            .map_err(|_| format!("media-server/turn-server@relay-ports {range} is not a range"))?,
        high.trim()
            .parse()
            .map_err(|_| format!("media-server/turn-server@relay-ports {range} is not a range"))?,
    );
    if relay_ports.0 == 0 || relay_ports.0 > relay_ports.1 {
        return Err(format!("media-server/turn-server@relay-ports {range} is not a range"));
    }
    let secret = property(SECRET);
    if secret.trim().is_empty() || secret.ends_with("CHANGEME") {
        return Err(format!("{SECRET} is not set"));
    }
    let number = |name: &str, default: u64| property(name).trim().parse::<u64>().unwrap_or(default);
    // the media port only, not every port of the media node's address
    let mut allowed_peers = vec![media_public];
    if media_bind != media_public && !media_bind.ip().is_unspecified() {
        allowed_peers.push(media_bind);
    }
    // another media node: `address:port`, or an address alone on this node's media port
    for extra in property("media-server/turn-server@allowed-peers")
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        let peer = extra.parse::<SocketAddr>().ok().or_else(|| {
            extra
                .parse::<IpAddr>()
                .ok()
                .map(|ip| SocketAddr::new(ip, media_public.port()))
        });
        match peer {
            Some(peer) => allowed_peers.push(peer),
            None => problems.push(format!(
                "media-server/turn-server@allowed-peers {extra} is not an address, so it is no relay peer"
            )),
        }
    }
    let mut known: Vec<IpAddr> = written_ip.into_iter().collect();
    known.extend([media_public.ip(), media_bind.ip()]);
    let own_configured = configured_addresses(property, &known);
    let bind = TurnBind {
        bind,
        port: udp,
        tls_port,
        tls443,
        public_host,
        relay_ports,
        secret: secret.trim().as_bytes().to_vec(),
        // a node that takes links: its paired nodes' usernames name their pairings (E16)
        pairings: moqui_core::edge::NodeRole::parse(&property(moqui_core::edge::NODE_ROLE)).takes_links(),
        limits: StreamLimits::default(),
    };
    let live = TurnLive {
        allowed_peers,
        max_allocations: usize::try_from(number("media-server/turn-server@max-allocations", 1_000)).unwrap_or(1_000),
        max_kbps: number("media-server/turn-server@max-kbps", 4_000),
        own_configured,
        fallback_ip: media_public.ip(),
        problems,
    };
    Ok(Some((bind, live)))
}

/// The address relays are reported at for `public_host`: itself when it is an address, else what `resolve` looks it up
/// as; none when it does not resolve.
pub(crate) fn public_ip_of(public_host: &str, resolve: &dyn Fn(&str) -> Option<IpAddr>) -> Option<IpAddr> {
    public_host.parse::<IpAddr>().ok().or_else(|| resolve(public_host))
}

/// The first address the system's resolver gives `host`.
fn system_resolve(host: &str) -> Option<IpAddr> {
    (host, 0)
        .to_socket_addrs()
        .ok()
        .and_then(|mut found| found.next())
        .map(|found| found.ip())
}

/// The URLs browsers get for these listeners.
pub(crate) fn urls(s: &TurnBind, bound: &Bound) -> Vec<String> {
    let host = if s.public_host.contains(':') {
        format!("[{}]", s.public_host)
    } else {
        s.public_host.clone()
    };
    let mut urls = Vec::new();
    if let Some(udp) = bound.udp {
        urls.push(format!("turn:{host}:{}?transport=udp", udp.port()));
    }
    if let Some(tcp) = bound.tcp {
        urls.push(format!("turn:{host}:{}?transport=tcp", tcp.port()));
    }
    if let Some(tls) = bound.tls {
        urls.push(format!("turns:{host}:{}?transport=tcp", tls.port()));
    }
    if let Some(tls443) = bound.tls443 {
        urls.push(format!("turns:{}:443?transport=tcp", tls443.ip()));
    }
    urls
}

/// The addresses the listeners bound.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Bound {
    pub udp: Option<SocketAddr>,
    pub tcp: Option<SocketAddr>,
    pub tls: Option<SocketAddr>,
    pub tls443: Option<SocketAddr>,
}

impl Bound {
    /// Whether no listener is open.
    pub(crate) fn is_empty(&self) -> bool {
        *self == Bound::default()
    }
}

enum In {
    Stream {
        from: SocketAddr,
        listen: SocketAddr,
        data: Vec<u8>,
    },
    Opened {
        listen: SocketAddr,
        remote: SocketAddr,
        tx: mpsc::Sender<Vec<u8>>,
        unproven: Arc<Unproven>,
    },
    Closed {
        listen: SocketAddr,
        remote: SocketAddr,
    },
    Revoke(String),
    Pairings(std::collections::HashMap<String, String>),
    /// The UDP listener, opened at the start or later.
    Udp(UdpSocket),
    /// A TCP or TLS listener opened at the start or later, served before any connection of it is handed in.
    Listen(SocketAddr),
    /// New settings in place ([`TurnLive`]).
    Live(Box<TurnLive>),
}

/// A client's connection as the loop knows it: what is written to it, and whether it holds a relay yet.
type Stream = (mpsc::Sender<Vec<u8>>, Arc<Unproven>);

/// A connection's place among those with no relay allocated yet ([`StreamLimits::max_unproven`]), until it has one.
struct Unproven {
    slot: Mutex<Option<SourceSlot>>,
    proven: AtomicBool,
}

impl Unproven {
    fn new(slot: SourceSlot) -> Self {
        Unproven {
            slot: Mutex::new(Some(slot)),
            proven: AtomicBool::new(false),
        }
    }

    /// The server allocated the connection a relay, which it does only for a proven credential.
    fn prove(&self) {
        self.proven.store(true, Ordering::Release);
        lock(&self.slot).take();
    }

    fn is_proven(&self) -> bool {
        self.proven.load(Ordering::Acquire)
    }
}

/// The TURN listeners, their tasks on the edge runtime and the thread of the server. [`TurnNode::shut`], or dropping it,
/// stops them.
pub(crate) struct TurnNode {
    tx: SyncSender<In>,
    stop: Arc<AtomicBool>,
    /// Tells the accept loops and every connection to end.
    stop_streams: watch::Sender<bool>,
    stopped: watch::Receiver<bool>,
    slots: SourceSlots,
    unproven: SourceSlots,
    limits: StreamLimits,
    runtime_dir: PathBuf,
    accepts: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    /// On a node that takes links, what hands the server the active pairings (E16).
    pairings: Mutex<Option<JoinHandle<()>>>,
    bound: Mutex<Bound>,
    /// The bind it was started for: a start with the same may take it over to open what it lacks.
    for_bind: TurnBind,
    /// Its own number, which the TURN slot of its factory holds while it is the one advertised.
    pub(crate) generation: u64,
    /// The registry's runs that hold it ([`TurnNode::hold`]): a run's stop stops it only while no newer run took it
    /// over. Counted, not read off its `Arc`, which the driver's revocations and readers upgrade for a moment.
    runs: std::sync::atomic::AtomicUsize,
}

impl TurnNode {
    /// The leg left: its credential is refused from now on, and its relays close.
    pub(crate) fn revoke(&self, leg: &str) {
        // waits only while the server's queue is full, which its thread drains
        let _ = self.tx.send(In::Revoke(leg.to_string()));
    }

    /// New settings in place: new permissions and allocations are held to the new peers and caps.
    pub(crate) fn apply(&self, live: &TurnLive) {
        let _ = self.tx.send(In::Live(Box::new(live.clone())));
    }

    /// A run of the registry holds it from now on, until [`TurnNode::let_go`].
    pub(crate) fn hold(&self) {
        self.runs.fetch_add(1, Ordering::AcqRel);
    }

    /// A run lets go of it: the runs that still hold it.
    pub(crate) fn let_go(&self) -> usize {
        self.runs.fetch_sub(1, Ordering::AcqRel).saturating_sub(1)
    }

    /// The runs that hold it now.
    pub(crate) fn runs(&self) -> usize {
        self.runs.load(Ordering::Acquire)
    }

    /// The listeners open now.
    pub(crate) fn bound(&self) -> Bound {
        *lock(&self.bound)
    }

    /// Whether a start for `bind` may take this server over (the same bind, and it has not been shut).
    pub(crate) fn takes_over(&self, bind: &TurnBind) -> bool {
        self.for_bind == *bind && !self.stop.load(Ordering::Acquire)
    }

    /// Open the listeners of its bind that are not open, each on its own: what did not, each with why (a port that does
    /// not bind, TLS with no certificate).
    pub(crate) fn open_missing(&self) -> Vec<String> {
        let s = &self.for_bind;
        let mut bound = lock(&self.bound);
        let mut failed = Vec::new();
        if let Some(p) = s.port {
            if bound.udp.is_none() {
                let opened = UdpSocket::bind((s.bind, p)).and_then(|socket| {
                    socket.set_nonblocking(true)?;
                    let at = socket.local_addr()?;
                    Ok((socket, at))
                });
                match opened {
                    Ok((socket, at)) => {
                        if self.tx.send(In::Udp(socket)).is_ok() {
                            bound.udp = Some(at);
                        }
                    }
                    Err(e) => failed.push(format!("{PORT} {p} (UDP) did not bind: {e}")),
                }
            }
            if bound.tcp.is_none() {
                match self.serve_stream((s.bind, p), None) {
                    Ok(at) => bound.tcp = Some(at),
                    Err(e) => failed.push(format!("{PORT} {p} (TCP) did not bind: {e}")),
                }
            }
        }
        let tls_wanted =
            (s.tls_port.is_some() && bound.tls.is_none()) || (s.tls443.is_some() && bound.tls443.is_none());
        let tls = if tls_wanted {
            match crate::tls::server_config(crate::tls::CertStore::new(self.runtime_dir.join("cert"))) {
                Ok(mut config) => {
                    config.alpn_protocols = Vec::new();
                    Some(TlsAcceptor::from(Arc::new(config)))
                }
                Err(e) => {
                    failed.push(format!("TURN TLS did not start: {}", e.message()));
                    None
                }
            }
        } else {
            None
        };
        if let (Some(p), None, Some(tls)) = (s.tls_port, bound.tls, &tls) {
            match self.serve_stream((s.bind, p), Some(tls.clone())) {
                Ok(at) => bound.tls = Some(at),
                Err(e) => failed.push(format!("{TLS_PORT} {p} did not bind: {e}")),
            }
        }
        if let (Some(ip), None, Some(tls)) = (s.tls443, bound.tls443, &tls) {
            match self.serve_stream((ip, 443), Some(tls.clone())) {
                Ok(at) => bound.tls443 = Some(at),
                Err(e) => failed.push(format!("{TLS443_HOST} {ip}:443 did not bind: {e}")),
            }
        }
        failed
    }

    /// Bind a TCP or TLS listener at `at` and serve it on the edge runtime, told to the server first; where it bound.
    fn serve_stream(&self, at: (IpAddr, u16), tls: Option<TlsAcceptor>) -> std::io::Result<SocketAddr> {
        let listener = std::net::TcpListener::bind(at)?;
        listener.set_nonblocking(true)?;
        let local = listener.local_addr()?;
        let runtime = crate::edge::handle();
        // registered with the edge runtime's reactor
        let listener = {
            let _entered = runtime.enter();
            TcpListener::from_std(listener)?
        };
        if self.tx.send(In::Listen(local)).is_err() {
            return Err(std::io::Error::other("the TURN server has stopped"));
        }
        let streams = Streams {
            tx: self.tx.clone(),
            stop: self.stopped.clone(),
            slots: self.slots.clone(),
            unproven: self.unproven.clone(),
            limits: self.limits,
        };
        lock(&self.accepts).push(runtime.spawn(accept(listener, tls, streams)));
        Ok(local)
    }

    /// On a node that takes links, hand the server the active pairings of `factory` now and as they change (E16), until
    /// it is shut.
    pub(crate) fn follow_pairings(&self, factory: &Arc<moqui_core::context::ExecutionContextFactory>) {
        let (factory, stop, tx) = (Arc::clone(factory), Arc::clone(&self.stop), self.tx.clone());
        let spawned = std::thread::Builder::new()
            .name("moqui-turn-pairings".to_string())
            .spawn(move || pairings_loop(&factory, &tx, &stop));
        match spawned {
            Ok(thread) => *lock(&self.pairings) = Some(thread),
            Err(err) => {
                tracing::error!("TURN: the pairings thread did not start, paired nodes' legs are refused: {err}")
            }
        }
    }

    /// Stop the server: its listeners close, its connections and relays with them, which ends every allocation. Once;
    /// a later call does nothing.
    pub(crate) fn shut(&self) {
        if self.stop.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.stop_streams.send(true);
        if let Some(thread) = lock(&self.thread).take() {
            let _ = thread.join();
        }
        if let Some(thread) = lock(&self.pairings).take() {
            let _ = thread.join();
        }
        // the listeners close as their loops end
        let accepts = std::mem::take(&mut *lock(&self.accepts));
        let _ = crate::edge::block_on(async move {
            let _ = tokio::time::timeout(Duration::from_secs(2), async move {
                for accept in accepts {
                    let _ = accept.await;
                }
            })
            .await;
        });
        *lock(&self.bound) = Bound::default();
    }
}

impl Drop for TurnNode {
    fn drop(&mut self) {
        self.shut();
    }
}

/// Starts a server for `s` with `live` in place and opens its listeners, each on its own: the server and what did not
/// open (each with why); Err only when none of those set opened, or its thread did not start.
pub(crate) fn start(runtime_dir: &Path, s: &TurnBind, live: &TurnLive) -> Result<(TurnNode, Vec<String>), String> {
    let public_ip = public_ip_of(&s.public_host, &system_resolve).unwrap_or_else(|| {
        tracing::warn!(
            "TURN: media-server/turn-server@public-host {} does not resolve; relays are reported at call media's {}",
            s.public_host,
            live.fallback_ip
        );
        live.fallback_ip
    });
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = sync_channel::<In>(MAX_INPUT);
    let config = TurnConfig {
        realm: s.public_host.clone(),
        secret: s.secret.clone(),
        allowed_peers: live.allowed_peers.clone(),
        max_allocations: live.max_allocations,
        max_per_user: 2,
        max_kbps: live.max_kbps,
        pairings: s.pairings,
        own_addresses: with_interfaces(&own_with(&live.own_configured, public_ip)),
    };
    let turn = Turn::new(config, &[]);
    let (stop_streams, stopped) = watch::channel(false);
    let (bind, range) = (s.bind, s.relay_ports);
    let own_configured = live.own_configured.clone();
    let stop_main = Arc::clone(&stop);
    let thread = std::thread::Builder::new()
        .name("moqui-turn".to_string())
        .spawn(move || run(turn, rx, bind, public_ip, range, own_configured, &stop_main))
        .map_err(|e| e.to_string())?;
    let node = TurnNode {
        tx,
        stop,
        stop_streams,
        stopped,
        slots: SourceSlots::new(s.limits.max_connections, s.limits.per_source),
        unproven: SourceSlots::new(s.limits.max_unproven, s.limits.unproven_per_source),
        limits: s.limits,
        runtime_dir: runtime_dir.to_path_buf(),
        accepts: Mutex::new(Vec::new()),
        thread: Mutex::new(Some(thread)),
        pairings: Mutex::new(None),
        bound: Mutex::new(Bound::default()),
        for_bind: s.clone(),
        generation: super::next_generation(),
        runs: std::sync::atomic::AtomicUsize::new(0),
    };
    let failed = node.open_missing();
    if node.bound().is_empty() {
        // dropped here, which stops its thread
        return Err(failed.join("; "));
    }
    Ok((node, failed))
}

/// How often the TURN server's pairings are read again: a new pairing's TURN credentials are taken, and a revoked
/// one's refused, within this.
const PAIRINGS_EVERY: Duration = Duration::from_secs(1);

/// On a node that takes links: the active pairings to the TURN server now and whenever they change, until `stop`. A
/// read that fails keeps the ones before (logged once until one works).
fn pairings_loop(factory: &Arc<moqui_core::context::ExecutionContextFactory>, tx: &SyncSender<In>, stop: &AtomicBool) {
    let mut held: Option<HashMap<String, String>> = None;
    let mut failing = false;
    let mut next = Instant::now();
    while !stop.load(Ordering::Acquire) {
        if Instant::now() >= next {
            next = Instant::now() + PAIRINGS_EVERY;
            let read = factory.entity().map_or_else(
                || Err(moqui_core::context::Error::new("no entity facade")),
                |facade| {
                    factory
                        .service_pools()
                        .call(move || Ok(moqui_core::edge::media::active_pairings(&facade)?))
                },
            );
            match read {
                Ok(now) => {
                    failing = false;
                    let now: HashMap<String, String> = now.into_iter().collect();
                    if held.as_ref() != Some(&now) {
                        let _ = tx.send(In::Pairings(now.clone()));
                        held = Some(now);
                    }
                }
                Err(err) if !failing => {
                    failing = true;
                    tracing::error!(
                        "TURN: the active pairings were not read, the last ones hold: {}",
                        err.message()
                    );
                }
                Err(_) => {}
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// This host's own addresses from the settings, with the address the server reports its relays at.
fn own_with(configured: &[IpAddr], public_ip: IpAddr) -> Vec<IpAddr> {
    let mut own = configured.to_vec();
    if !own.contains(&public_ip) {
        own.push(public_ip);
    }
    own
}

fn run(
    mut turn: Turn,
    rx: Receiver<In>,
    bind: IpAddr,
    public_ip: IpAddr,
    range: (u16, u16),
    mut own_configured: Vec<IpAddr>,
    stop: &AtomicBool,
) {
    own_configured = own_with(&own_configured, public_ip);
    let mut udp: Option<UdpSocket> = None;
    let mut listen_udp: Option<SocketAddr> = None;
    // by the address the server reports (the public one), the socket bound on `bind`
    let mut relays: HashMap<SocketAddr, UdpSocket> = HashMap::new();
    let mut streams: HashMap<(SocketAddr, SocketAddr), Stream> = HashMap::new();
    let mut cursor = relay_start(range);
    let mut buf = vec![0u8; 2_048];
    let mut next = Instant::now();
    // the host's addresses change (a new IPv6 prefix, DHCP): read them again now and then (SEC-COM-18)
    let mut next_own = Instant::now() + OWN_ADDRESSES_EVERY;
    // a message the wait below took
    let mut waited: Option<In> = None;
    while !stop.load(Ordering::Acquire) {
        let mut busy = false;
        let now = Instant::now();
        while let Some(message) = waited.take().or_else(|| rx.try_recv().ok()) {
            busy = true;
            match message {
                In::Stream { from, listen, data } => turn.handle_client(now, Proto::Tcp, from, listen, &data),
                In::Opened {
                    listen,
                    remote,
                    tx,
                    unproven,
                } => {
                    streams.insert((listen, remote), (tx, unproven));
                }
                In::Closed { listen, remote } => {
                    streams.remove(&(listen, remote));
                }
                In::Revoke(leg) => turn.revoke_leg(now, &leg),
                In::Pairings(pairings) => turn.set_pairings(now, pairings),
                In::Udp(socket) => {
                    listen_udp = socket.local_addr().ok();
                    if let Some(at) = listen_udp {
                        turn.add_listener(Proto::Udp, at);
                    }
                    udp = Some(socket);
                }
                In::Listen(at) => turn.add_listener(Proto::Tcp, at),
                In::Live(live) => {
                    turn.set_policy(live.allowed_peers, live.max_allocations, live.max_kbps);
                    own_configured = own_with(&live.own_configured, public_ip);
                    turn.set_own_addresses(with_interfaces(&own_configured));
                }
            }
        }
        if let (Some(socket), Some(listen)) = (&udp, listen_udp) {
            for _ in 0..64 {
                match socket.recv_from(&mut buf) {
                    Ok((n, from)) => {
                        busy = true;
                        turn.handle_client(now, Proto::Udp, from, listen, &buf[..n]);
                    }
                    Err(_) => break,
                }
            }
        }
        for (relayed, socket) in &relays {
            for _ in 0..16 {
                match socket.recv_from(&mut buf) {
                    Ok((n, from)) => {
                        busy = true;
                        turn.handle_peer(now, from, *relayed, &buf[..n]);
                    }
                    Err(_) => break,
                }
            }
        }
        if now >= next_own {
            turn.set_own_addresses(with_interfaces(&own_configured));
            next_own = now + OWN_ADDRESSES_EVERY;
        }
        if now >= next {
            turn.handle_timeout(now);
            next = turn.next_timeout(now);
        }
        while let Some(out) = turn.poll_output() {
            busy = true;
            match out {
                TurnOutput::Transmit { proto, from, to, data } => {
                    if Some(from) == listen_udp && proto == Proto::Udp {
                        if let Some(socket) = &udp {
                            let _ = socket.send_to(&data, to);
                        }
                    } else if let Some(socket) = relays.get(&from) {
                        let _ = socket.send_to(&data, to);
                    } else if let Some((tx, _)) = streams.get(&(from, to)) {
                        match tx.try_send(data) {
                            Ok(()) => {}
                            // the client does not read what it is sent: dropping its sender closes the connection
                            Err(mpsc::error::TrySendError::Full(_)) => {
                                tracing::debug!("TURN: {to} does not read what it is sent; its connection is closed");
                                streams.remove(&(from, to));
                            }
                            Err(mpsc::error::TrySendError::Closed(_)) => {
                                streams.remove(&(from, to));
                            }
                        }
                    }
                }
                TurnOutput::AllocateRelay {
                    listen,
                    proto,
                    client,
                    family,
                } => {
                    let bound = bind_relay(bind, range, &mut cursor);
                    let reported = bound.as_ref().map(|(_, addr)| SocketAddr::new(public_ip, addr.port()));
                    if let (Some((socket, _)), Some(reported)) = (bound, reported) {
                        relays.insert(reported, socket);
                        if let Some((_, unproven)) = streams.get(&(listen, client)).filter(|_| proto == Proto::Tcp) {
                            unproven.prove();
                        }
                    }
                    turn.relay_allocated(now, listen, proto, client, family, reported.ok_or(()));
                }
                TurnOutput::CloseRelay { relayed } => {
                    relays.remove(&relayed);
                }
                TurnOutput::CloseStream { local, remote } => {
                    streams.remove(&(local, remote));
                }
            }
        }
        if !busy {
            // UDP is read by polling its sockets, so with any open the wait is as short as before; with only TCP and
            // TLS clients, what they send ends the wait at once and the server's own timers end it otherwise
            let wait = if udp.is_some() || !relays.is_empty() {
                POLL_UDP
            } else {
                next.saturating_duration_since(Instant::now()).clamp(POLL_UDP, MAX_WAIT)
            };
            match rx.recv_timeout(wait) {
                Ok(message) => waited = Some(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// The most relay ports one allocation tries: a server started beside another (plans/archive/Runtime-Config.md RC8) shares the
/// range with it, whose relays may hold many of its ports in a row.
const RELAY_TRIES: u32 = 2_048;

/// Where in `range` a server begins to look for relay ports: at an offset of its own, so two servers on one range
/// (a new one beside the old one) do not walk the same ports.
fn relay_start(range: (u16, u16)) -> u16 {
    let span = u32::from(range.1 - range.0) + 1;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.subsec_nanos())
        .unwrap_or(0);
    let offset = (nanos ^ std::process::id().rotate_left(16)) % span;
    range.0 + u16::try_from(offset).unwrap_or(0)
}

/// A UDP socket on the next free port of the range, from `cursor`, trying at most [`RELAY_TRIES`] of them.
fn bind_relay(bind: IpAddr, range: (u16, u16), cursor: &mut u16) -> Option<(UdpSocket, SocketAddr)> {
    let span = u32::from(range.1 - range.0) + 1;
    for _ in 0..span.min(RELAY_TRIES) {
        let port = *cursor;
        *cursor = if *cursor >= range.1 { range.0 } else { *cursor + 1 };
        if let Ok(socket) = UdpSocket::bind((bind, port)) {
            if socket.set_nonblocking(true).is_ok() {
                if let Ok(addr) = socket.local_addr() {
                    return Some((socket, addr));
                }
            }
        }
    }
    tracing::warn!("TURN: no free relay port in {}-{}", range.0, range.1);
    None
}

/// What the accept loops and connection tasks share.
#[derive(Clone)]
struct Streams {
    tx: SyncSender<In>,
    stop: watch::Receiver<bool>,
    slots: SourceSlots,
    unproven: SourceSlots,
    limits: StreamLimits,
}

/// Put `message` on the server's queue, waiting while it is full (the server's thread drains it) so a client that
/// sends faster than the server reads is held back by its own connection. False once the server has stopped.
async fn deliver(tx: &SyncSender<In>, mut message: In) -> bool {
    loop {
        match tx.try_send(message) {
            Ok(()) => return true,
            Err(TrySendError::Full(back)) => {
                message = back;
                tokio::time::sleep(POLL_UDP).await;
            }
            Err(TrySendError::Disconnected(_)) => return false,
        }
    }
}

/// True once `stop` says so, or its sender is gone.
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stop| *stop).await;
}

/// One TCP or TLS listener: each connection within the slots of [`StreamLimits`] is a task of its own, until a stop.
async fn accept(listener: TcpListener, tls: Option<TlsAcceptor>, streams: Streams) {
    let Ok(listen) = listener.local_addr() else { return };
    let mut stop = streams.stop.clone();
    loop {
        let accepted = tokio::select! {
            () = stopped(&mut stop) => return,
            accepted = listener.accept() => accepted,
        };
        let (stream, remote) = match accepted {
            Ok(accepted) => accepted,
            Err(e) => {
                // out of file descriptors and the like: try again shortly
                tracing::debug!("TURN: an accept on {listen} failed: {e}");
                tokio::time::sleep(Duration::from_millis(20)).await;
                continue;
            }
        };
        let (Ok(slot), Ok(unproven)) = (streams.slots.take(remote.ip()), streams.unproven.take(remote.ip())) else {
            tracing::debug!("TURN: a connection from {remote} closed: too many from there or in all");
            continue;
        };
        let (tls, streams) = (tls.clone(), streams.clone());
        tokio::spawn(async move {
            connection(stream, listen, remote, tls, streams, Arc::new(Unproven::new(unproven))).await;
            drop(slot);
        });
    }
}

/// One connection, from its open to its close: told to the server at both ends whatever ends it, so its allocations
/// end with it.
async fn connection(
    stream: TcpStream,
    listen: SocketAddr,
    remote: SocketAddr,
    tls: Option<TlsAcceptor>,
    streams: Streams,
    unproven: Arc<Unproven>,
) {
    let _ = stream.set_nodelay(true);
    let opened = Instant::now();
    let (out_tx, mut out) = mpsc::channel::<Vec<u8>>(streams.limits.max_queued.max(1));
    if !deliver(
        &streams.tx,
        In::Opened {
            listen,
            remote,
            tx: out_tx,
            unproven: Arc::clone(&unproven),
        },
    )
    .await
    {
        return;
    }
    let mut stop = streams.stop.clone();
    let link = Link {
        listen,
        remote,
        tx: &streams.tx,
        limits: streams.limits,
        opened,
        unproven: &unproven,
    };
    match tls {
        Some(acceptor) => {
            let handshake = tokio::select! {
                () = stopped(&mut stop) => None,
                done = tokio::time::timeout(streams.limits.handshake, acceptor.accept(stream)) => Some(done),
            };
            match handshake {
                Some(Ok(Ok(stream))) => serve(stream, &link, &mut out, &mut stop).await,
                Some(Ok(Err(e))) => tracing::debug!("TURN TLS with {remote} did not start: {e}"),
                Some(Err(_)) => tracing::debug!(
                    "TURN: {remote} did not finish its TLS handshake within {:?}",
                    streams.limits.handshake
                ),
                None => {}
            }
        }
        None => serve(stream, &link, &mut out, &mut stop).await,
    }
    deliver(&streams.tx, In::Closed { listen, remote }).await;
}

/// What one connection's task serves it with.
struct Link<'a> {
    listen: SocketAddr,
    remote: SocketAddr,
    tx: &'a SyncSender<In>,
    limits: StreamLimits,
    opened: Instant,
    unproven: &'a Unproven,
}

/// One TCP or TLS client: its stream split into messages for the server, and what the server sends it written back,
/// until it closes, misses its handshake or idle deadline, stops reading (its queue's sender dropped, or a write that
/// does not finish in [`WRITE_TIMEOUT`]) or the listeners stop.
async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    link: &Link<'_>,
    out: &mut mpsc::Receiver<Vec<u8>>,
    stop: &mut watch::Receiver<bool>,
) {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4_096];
    let mut spoke = false;
    let mut active = link.opened;
    loop {
        // the first whole message is due within the handshake deadline, a relay within the allocate one, and something
        // read or written within idle
        let idle_end = active + link.limits.idle;
        let allocate_end = link.opened + link.limits.allocate;
        let deadline = if !spoke {
            idle_end.min(link.opened + link.limits.handshake)
        } else if link.unproven.is_proven() {
            idle_end
        } else {
            idle_end.min(allocate_end)
        };
        tokio::select! {
            () = stopped(stop) => return,
            read = stream.read(&mut chunk) => {
                let n = match read {
                    Ok(0) | Err(_) => return,
                    Ok(n) => n,
                };
                active = Instant::now();
                buf.extend_from_slice(&chunk[..n]);
                while let Some(len) = frame_len(&buf) {
                    if buf.len() < len {
                        break;
                    }
                    spoke = true;
                    let data: Vec<u8> = buf.drain(..len).collect();
                    let message = In::Stream {
                        from: link.remote,
                        listen: link.listen,
                        data,
                    };
                    if !deliver(link.tx, message).await {
                        return;
                    }
                }
                if buf.len() > MAX_STREAM_BUFFER {
                    return;
                }
            }
            sent = out.recv() => {
                // None: the server dropped the sender, as for a client that does not read what it is sent
                let Some(data) = sent else { return };
                let written = tokio::time::timeout(WRITE_TIMEOUT, async {
                    stream.write_all(&data).await?;
                    stream.flush().await
                })
                .await;
                if !matches!(written, Ok(Ok(()))) {
                    return;
                }
                active = Instant::now();
            }
            () = tokio::time::sleep_until(deadline.into()) => {
                if spoke && link.unproven.is_proven() && Instant::now() < idle_end {
                    // the relay came while the deadline for it was waited for
                    continue;
                }
                if Instant::now() >= idle_end {
                    tracing::debug!("TURN: {} was idle for {:?}", link.remote, link.limits.idle);
                } else if spoke {
                    tracing::debug!("TURN: {} had no relay allocated within {:?}", link.remote, link.limits.allocate);
                } else {
                    tracing::debug!("TURN: {} sent no message within {:?}", link.remote, link.limits.handshake);
                }
                return;
            }
        }
    }
}

#[cfg(test)]
#[path = "turn_tests.rs"]
mod tests;
