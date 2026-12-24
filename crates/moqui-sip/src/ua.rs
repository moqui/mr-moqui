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

//! The SIP user agent and B2BUA toward trunk providers (plans/archive/Comms-Framework.md §5.2; D-V1: rsipstack), on Tokio.
//!
//! [`Ua::start`] binds the listeners (UDP, TCP, TLS) and serves them, and [`Ua::open_missing`] opens one that did not
//! bind on the running endpoint later; the host hears what happens through a channel of [`UaEvent`]s and acts through
//! [`Ua`]'s methods. It runs no business logic: whether a call may ring a user, which trunk a number uses and whether a
//! destination is allowed are the voice services', asked by the host. What is checked here is what protects the
//! listener and the trunks whatever the services say:
//!
//! - **Who may call in.** An INVITE is taken from a trunk's signaling addresses (its host's addresses and the
//!   `inbound` ones its profile lists), or, for a PBX trunk only ([`TrunkConfig::inbound_digest`]), with a digest
//!   answer for its username. A provider trunk's credentials are its account's at the provider, so they never open the
//!   listener: anyone could guess them online. Anything else is challenged ([`crate::digest::NonceBook`]: expiring
//!   nonces, nonce counts that cannot be replayed), and each failed answer counts against its source address
//!   ([`crate::guard`]): at the limit everything from that address is dropped unanswered, before a transaction is made.
//!   No account is locked. An `inbound` range wider than /8 (IPv4) or /32 (IPv6) is ignored.
//! - **Floods.** New requests are held to a rate per source, and dropped while the endpoint runs its most
//!   transactions; those of sources it does not know to a rate for all of them too, with a quarter of the transactions
//!   kept for the known (`strangers`); stream connections past their cap are closed ([`crate::guard::RequestGate`]). A TLS client is
//!   counted from its accept: at most [`MAX_TLS_HANDSHAKES`] handshakes at once, [`TLS_HANDSHAKES_PER_SOURCE`] from one
//!   source, each within [`TLS_HANDSHAKE`] or closed (plans/archive/High-Level-Review.md HL-031); this UA accepts TLS itself
//!   and hands the stream to rsipstack, whose own TLS listener has no handshake deadline.
//! - **Credentials.** A trunk's digest credentials answer only its realm and the algorithms its profile allows
//!   ([`crate::digest::answer`]); a challenge for anything else fails the registration or the call, with the reason.
//! - **Outbound.** CANCEL while ringing, forked answers (the first wins, the others are ACKed and ended with BYE) and
//!   a 2xx that crosses a CANCEL (ACK and BYE) are rsipstack's dialog layer; [`crate::race`] decides the outcome the
//!   host is told, and the ring timeout.
//! - **Trunk hosts.** A trunk's host is looked up by SRV when it has no port ([`crate::resolve`]); registration, pings
//!   and calls go to its targets in order and fail over to the next, and calls in are taken from each. TLS names the
//!   trunk's host, never an SRV target.
//! - **Phones (V4).** With [`UaConfig::registrar`], desk and soft phones register here, ring over the flows they
//!   opened, and place calls signed with their credentials (`ua_phones.rs`).
//!
//! Each leg has the id the host gives it (the call's `callLegId`). Hold is a re-INVITE either way: the other side's
//! comes to the host as [`UaEvent::Reoffer`] for its answer; the host's goes out with [`Ua::reinvite`].

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use moqui_lib::sync::lock;
use rsipstack::dialog::dialog::{Dialog, DialogState, DialogStateReceiver, TerminatedReason};
use rsipstack::dialog::dialog_layer::DialogLayer;
use rsipstack::dialog::invitation::InviteOption;
use rsipstack::dialog::invite_dialog::InviteDialog;
use rsipstack::sip::prelude::{HeadersExt, ToTypedHeader};
use rsipstack::sip::{Header, Method, Request, Response, SipMessage, StatusCode, StatusCodeKind, Uri};
use rsipstack::transaction::endpoint::{Endpoint, EndpointInner, TransportEventInspector};
use rsipstack::transaction::key::{TransactionKey, TransactionRole};
use rsipstack::transaction::transaction::Transaction;
use rsipstack::transaction::{make_tag, random_text};
use rsipstack::transport::connection::TransportEvent;
use rsipstack::transport::tcp_listener::TcpListenerConnection;
use rsipstack::transport::tls::TlsConnection;
use rsipstack::transport::udp::UdpConnection;
use rsipstack::transport::{SipAddr, SipConnection, TlsConfig, TransportLayer};
use rsipstack::EndpointBuilder;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::digest::{self, Algorithm, Authorization, Challenge, Credentials, NonceBook, Verdict};
use crate::guard::{Admit, Failure, GuardPolicy, RequestGate, RequestLimits, SourceGuard};
use crate::race::{self, Race};
use crate::registrar::{Binding, Registrar};
use crate::resolve::{self, Resolver, SystemResolver};
use crate::strangers::{room_for_strangers, Strangers};

#[path = "ua_phones.rs"]
mod phones;
pub use phones::{aor_key, BindingChange, DeviceDirectory, DeviceRing, PhoneDevice, RegistrarConfig};
use phones::{Caller, Phones};

/// How long a challenge's nonce lasts.
const NONCE_SECONDS: u64 = 300;
/// How long a TLS client has from its accept to the end of its handshake ([`UaConfig::tls_handshake`] in a test).
pub const TLS_HANDSHAKE: Duration = Duration::from_secs(10);
/// TLS handshakes under way at once; a connection past it is closed at once.
pub const MAX_TLS_HANDSHAKES: usize = 128;
/// Of [`MAX_TLS_HANDSHAKES`], those from one source (an IPv6 /64 is one).
pub const TLS_HANDSHAKES_PER_SOURCE: usize = 8;
/// How long the host has to decide an incoming call.
const DECIDE_WAIT: Duration = Duration::from_secs(10);
/// The registration interval asked of a trunk, and the longest wait after a failure.
const REGISTER_EXPIRES: u32 = 300;
const MAX_BACKOFF: Duration = Duration::from_secs(300);
/// How long a REGISTER waits for its answer.
const REGISTER_WAIT: Duration = Duration::from_secs(32);
/// How often a trunk that does not register is pinged with OPTIONS, unless [`UaConfig::trunk_ping`] says otherwise.
const TRUNK_PING: Duration = Duration::from_secs(60);
/// How long an OPTIONS ping waits for its answer, at most.
const PING_WAIT: Duration = Duration::from_secs(8);
/// The OPTIONS pings in a row with no answer before a trunk is told failed: a failed trunk is left out of the emergency
/// readiness and the calls' capabilities, so one lost ping must not do that.
const PING_FAILURES: u32 = 3;
/// The early answers kept at most, and how long one waits for its leg.
const MAX_EARLY: usize = 1_000;
const EARLY_TTL: Duration = Duration::from_secs(30);
/// The widest `inbound` ranges taken: an IPv4 /8, an IPv6 /32.
const MIN_V4_PREFIX: u32 = 8;
const MIN_V6_PREFIX: u32 = 32;
/// How long a TCP or TLS connection to one of a trunk's targets may take before the next is tried.
const CONNECT_WAIT: Duration = Duration::from_secs(5);

/// A signaling transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Udp,
    Tcp,
    Tls,
}

impl Transport {
    pub fn parse(text: &str) -> Option<Transport> {
        match text.trim().to_ascii_lowercase().as_str() {
            "udp" => Some(Transport::Udp),
            "tcp" => Some(Transport::Tcp),
            "tls" => Some(Transport::Tls),
            _ => None,
        }
    }

    fn sip(self) -> rsipstack::sip::Transport {
        match self {
            Transport::Udp => rsipstack::sip::Transport::Udp,
            Transport::Tcp => rsipstack::sip::Transport::Tcp,
            Transport::Tls => rsipstack::sip::Transport::Tls,
        }
    }

    pub(crate) fn default_port(self) -> u16 {
        if self == Transport::Tls {
            5061
        } else {
            5060
        }
    }

    fn param(self) -> &'static str {
        match self {
            Transport::Udp => "udp",
            Transport::Tcp => "tcp",
            Transport::Tls => "tls",
        }
    }
}

/// A trunk, as the voice services give it (`get#EngineConfig`).
#[derive(Debug, Clone)]
pub struct TrunkConfig {
    pub id: String,
    pub host: String,
    /// `None`: the ports of the host's SRV records, else the transport's default ([`crate::resolve`]).
    pub port: Option<u16>,
    pub transport: Transport,
    pub credentials: Credentials,
    /// The domain of From and To when it is not the host.
    pub domain: Option<String>,
    pub register: bool,
    /// Addresses (or CIDR ranges) the provider sends calls from, besides the host's own.
    pub inbound: Vec<String>,
    /// Calls in may sign in with this trunk's digest credentials from any address: a PBX's profile only. A provider's
    /// calls come only from its addresses (or to its registration).
    pub inbound_digest: bool,
    /// Its media must be SRTP.
    pub srtp: bool,
    /// The number whose person set the trunk up from the number's account at the provider (a JMP number); `None` for an
    /// administrator's trunk. It carries that number alone (a call in on it is to that number), and its host is reached
    /// at public addresses only.
    pub own_number: Option<String>,
}

impl TrunkConfig {
    fn port(&self) -> u16 {
        self.port.unwrap_or(self.transport.default_port())
    }

    /// A number at the trunk: its host with any port that is not the transport's default, and the transport.
    fn uri(&self, number: &str) -> String {
        let host = if self.host.contains(':') && !self.host.starts_with('[') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let port = if self.port() == self.transport.default_port() {
            String::new()
        } else {
            format!(":{}", self.port())
        };
        let transport = if self.transport == Transport::Udp {
            String::new()
        } else {
            format!(";transport={}", self.transport.param())
        };
        format!("sip:{number}@{host}{port};user=phone{transport}")
    }

    fn domain(&self) -> &str {
        self.domain.as_deref().filter(|d| !d.is_empty()).unwrap_or(&self.host)
    }

    /// Whether this is a number's own trunk and `called` (a Request-URI's user) is that number, as the provider writes
    /// it (with or without its country code), or the account's username, which the trunk's registration gives as its
    /// contact.
    fn carries(&self, called: &str) -> bool {
        let Some(own) = &self.own_number else { return false };
        let digits = |number: &str| number.chars().filter(char::is_ascii_digit).collect::<String>();
        let number = digits(called);
        (!called.is_empty() && called == self.credentials.username)
            || (number.len() >= 10 && digits(own).ends_with(&number))
    }

    fn has_credentials(&self) -> bool {
        !self.credentials.username.is_empty() && !self.credentials.password.is_empty()
    }
}

/// Where the UA listens, and how it introduces itself.
#[derive(Clone, Default)]
pub struct UaConfig {
    pub udp: Option<SocketAddr>,
    pub tcp: Option<SocketAddr>,
    /// The TLS listener with its certificate chain and key, PEM.
    pub tls: Option<(SocketAddr, Vec<u8>, Vec<u8>)>,
    /// The host name or address in Contact headers (the bound address by default).
    pub public_host: Option<String>,
    /// The CA certificates (PEM) for TLS to trunks; without them a trunk's certificate cannot be verified.
    pub ca_pem: Option<Vec<u8>>,
    /// The realm of this UA's challenges.
    pub realm: String,
    pub guard: GuardPolicy,
    pub limits: RequestLimits,
    /// Take and give no MD5 digest: a challenge offers SHA-256 alone, an MD5 answer is as none, and a trunk's MD5
    /// challenge is not answered.
    pub refuse_md5: bool,
    pub user_agent: String,
    /// The registrar for desk and soft phones (V4); `None` keeps it off, and a REGISTER is refused.
    pub registrar: Option<RegistrarConfig>,
    /// How often a trunk that does not register is pinged with OPTIONS, so its status shows it up or down (60 seconds
    /// when `None`).
    pub trunk_ping: Option<Duration>,
    /// How long a TLS client has to finish its handshake ([`TLS_HANDSHAKE`] when `None`).
    pub tls_handshake: Option<Duration>,
    /// The DNS lookups of trunk hosts ([`SystemResolver`] when `None`; fixed records in a test).
    pub resolver: Option<Arc<dyn Resolver>>,
}

/// The addresses the listeners bound.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Bound {
    pub udp: Option<SocketAddr>,
    pub tcp: Option<SocketAddr>,
    pub tls: Option<SocketAddr>,
}

/// A trunk's registration state, or for a trunk that does not register its answer to OPTIONS pings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrunkState {
    Registered,
    /// A trunk that does not register answered an OPTIONS ping (any final answer: the server is there).
    Reachable,
    Failed(String),
    Unregistered,
}

/// Why a leg ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndReason {
    /// The other side hung up.
    Bye,
    /// This side hung up.
    Hangup,
    /// The caller gave up before an answer (either side).
    Canceled,
    /// It rang out.
    TimedOut,
    /// 486 Busy Here: this side is busy (a phone on another call); the call may still be answered elsewhere.
    Busy,
    /// 603 Decline or 600 Busy Everywhere: the person refused the call, on every device (V3).
    Declined,
    /// Refused or failed with this status, or with none.
    Failed(Option<u16>),
}

/// An incoming call for the host to decide.
#[derive(Debug)]
pub struct IncomingCall {
    pub trunk_id: String,
    /// The number called (the Request-URI's user part).
    pub to: String,
    pub from: String,
    pub from_name: Option<String>,
    pub call_id: String,
    /// The caller's SDP offer.
    pub offer: String,
    pub source: SocketAddr,
    /// A registered phone's call (its `sipDeviceId`): `trunk_id` is empty and `to` is the number or user it dialed.
    pub device: Option<String>,
    pub reply: oneshot::Sender<Decision>,
}

/// The host's decision on an incoming call.
#[derive(Debug)]
pub enum Decision {
    /// Ring (180) as this leg; [`Ua::answer`] sends the answer SDP with the 200 later.
    Ring {
        leg: String,
        answer: String,
    },
    Reject(u16),
}

/// What happened, for the host.
#[derive(Debug)]
pub enum UaEvent {
    Incoming(IncomingCall),
    /// An outbound leg rings at the other end.
    Ringing {
        leg: String,
    },
    /// An outbound leg was answered, with the other side's SDP answer.
    Answered {
        leg: String,
        answer: String,
    },
    /// A leg ended, and how; `code` is the SIP status of a failure.
    Ended {
        leg: String,
        reason: EndReason,
    },
    /// The other side's re-INVITE (hold, resume, a new address): the host replies with its answer, or `None` to
    /// refuse it (488).
    Reoffer {
        leg: String,
        offer: String,
        reply: oneshot::Sender<Option<String>>,
    },
    TrunkStatus {
        trunk: String,
        state: TrunkState,
    },
    /// A failed digest from `source`; `blocked` when it just blocked the address.
    AuthFailure {
        source: IpAddr,
        username: String,
        blocked: bool,
    },
    /// A phone's binding was added, refreshed or removed (it expired, it unregistered, its flow closed, or its device
    /// was rotated or revoked).
    Binding {
        change: BindingChange,
        binding: Binding,
    },
    /// A leg's far end sent REFER (a desk phone's blind transfer): the user part of its `Refer-To`, a username or a
    /// number. The host answers `reply` with whether the transfer was taken, before the REFER is answered: 202 and a
    /// NOTIFY of `200 OK` when it was, 403 when it was refused or no answer came in time.
    Refer {
        leg: String,
        target: String,
        reply: oneshot::Sender<bool>,
    },
    /// A device leg ([`Ua::ring_device`]) was answered by one of its bindings, which signals from `source`.
    DeviceAnswered {
        leg: String,
        answer: String,
        source: SocketAddr,
    },
}

/// An outbound call for a trunk.
#[derive(Debug, Clone)]
pub struct DialRequest {
    pub leg: String,
    pub trunk: String,
    /// The number called, E.164 (or an emergency number as dialed).
    pub to: String,
    /// The number presented, E.164.
    pub from: String,
    pub from_name: Option<String>,
    pub offer: String,
    pub ring_timeout: Duration,
    /// Extra headers, as `(name, value)` (an emergency call's callback and location, for example).
    pub headers: Vec<(String, String)>,
}

enum LegKind {
    Outbound,
    Inbound,
}

struct Leg {
    kind: LegKind,
    dialog: Option<InviteDialog>,
    /// The host hung up before an answer.
    give_up: Option<oneshot::Sender<()>>,
    /// An inbound leg's answer SDP for its 200.
    answer: Option<String>,
    answered: bool,
}

struct TrunkEntry {
    config: TrunkConfig,
    /// Where its host resolved to, in the order they are tried ([`resolve::targets`]): its calls go there, and calls
    /// in are taken from each of their addresses.
    targets: Vec<SocketAddr>,
    stop: CancellationToken,
    /// Answered when its registration or ping loop has ended, its last REGISTER (Expires 0) sent
    /// ([`Ua::unregister_trunks`]).
    ended: Option<tokio::sync::oneshot::Receiver<()>>,
}

impl TrunkEntry {
    /// Whether the trunk's calls come from `ip`: one of its targets, or in its inbound addresses.
    fn is_at(&self, ip: IpAddr) -> bool {
        self.targets.iter().any(|a| a.ip() == ip) || self.config.inbound.iter().any(|e| matches_address(ip, e))
    }
}

struct Inner {
    endpoint: Arc<EndpointInner>,
    dialogs: Arc<DialogLayer>,
    events: mpsc::UnboundedSender<UaEvent>,
    trunks: Mutex<HashMap<String, TrunkEntry>>,
    legs: Mutex<HashMap<String, Leg>>,
    /// Answers given before their leg's decision arrived, with when; past [`EARLY_TTL`] they are dropped.
    early: Mutex<HashMap<String, Instant>>,
    guard: Arc<Mutex<SourceGuard>>,
    nonces: Mutex<NonceBook>,
    /// The registrar's other realms (lower case), each with its own nonces: device domains besides the configured
    /// realm ([`Ua::set_device_realms`]).
    device_realms: Mutex<HashMap<String, NonceBook>>,
    /// [`UaConfig::refuse_md5`].
    refuse_md5: bool,
    /// The listeners open now, each as it opened: at the start or later ([`Ua::open_missing`]).
    bound: Mutex<Bound>,
    /// The UDP and TCP listeners [`UaConfig`] set, which [`Ua::open_missing`] opens while they are not open.
    udp_set: Option<SocketAddr>,
    tcp_set: Option<SocketAddr>,
    /// How long a TLS client has to finish its handshake.
    tls_handshake: Duration,
    /// The ports of the TCP and TLS listeners, shared with the block inspector, which takes a connection on one as
    /// accepted, so it is closed unless it authenticates in time (SEC-COM-26): each port is in it before its listener
    /// takes a connection. The connection caps hold on every stream connection, whatever its port.
    listen_ports: ListenPorts,
    /// One [`Ua::open_missing`] at a time, so two never bind the same listener.
    opening: tokio::sync::Mutex<()>,
    public_host: Option<String>,
    stop: CancellationToken,
    /// The registrar, when it is on.
    phones: Option<Phones>,
    /// How often a trunk that does not register is pinged.
    trunk_ping: Duration,
    resolver: Arc<dyn Resolver>,
    /// The CA certificates for TLS to trunks.
    ca_pem: Option<Vec<u8>>,
    /// The TLS connections opened to trunks, by address and the host name their handshake named.
    tls_flows: Mutex<HashMap<(SocketAddr, String), SipConnection>>,
    /// The stream connections, by their remote address, on which a request authenticated (SEC-COM-26).
    authenticated: Authenticated,
    /// The listeners set that did not bind at the last try, each with why ([`Ua::failed`]).
    failed: Mutex<Vec<String>>,
}

/// The stream connections, by remote address, on which a request authenticated: a phone's REGISTER or call, a PBX
/// trunk's digest. An accepted connection not among them, and not a trunk's, is closed after
/// `sip-server/limits@unauthenticated-seconds` (SEC-COM-26).
type Authenticated = Arc<Mutex<HashSet<SocketAddr>>>;

/// The ports of this side's TCP and TLS listeners, one entry for each listener, which the user agent adds to as a
/// listener opens and the block inspector reads (plans/archive/Runtime-Config.md RC11-d).
type ListenPorts = Arc<std::sync::RwLock<Vec<u16>>>;

/// The running user agent. Dropping it does not stop it: call [`Ua::shutdown`].
#[derive(Clone)]
pub struct Ua {
    inner: Arc<Inner>,
}

/// Drops what blocked sources send, before rsipstack makes a transaction of it.
/// Drops what a blocked source sends, and holds new requests and stream connections to their limits
/// ([`RequestGate`]), before rsipstack makes a transaction of them.
struct BlockInspector {
    guard: Arc<Mutex<SourceGuard>>,
    gate: Arc<Mutex<RequestGate>>,
    /// The new requests of unknown sources, all together; none while the rate per source is off.
    strangers: Option<Mutex<Strangers>>,
    /// The endpoint, once built, for its running transactions.
    endpoint: Arc<std::sync::OnceLock<std::sync::Weak<EndpointInner>>>,
    /// The dialogs, once made, which say whether a request with a To tag is in one.
    dialogs: Arc<std::sync::OnceLock<std::sync::Weak<DialogLayer>>>,
    /// The registrar's bindings, which end with the stream connection they came over.
    phones: Option<(Arc<Mutex<Registrar>>, mpsc::UnboundedSender<UaEvent>)>,
    /// The INVITEs this inspector let through lately, by their Via ([`invite_key`]): what a CANCEL or a non-2xx ACK
    /// names, looked up in O(1).
    invites: Mutex<AdmittedInvites>,
    /// The connections that authenticated, shared with the user agent.
    authenticated: Authenticated,
    /// The user agent, once made, for its trunks' addresses.
    inner: Arc<std::sync::OnceLock<std::sync::Weak<Inner>>>,
    /// The ports of this side's TCP and TLS listeners, shared with the user agent, which adds a listener opened later:
    /// a connection on one was accepted, not dialed, and is closed unless it authenticates in time (SEC-COM-26).
    listen_ports: ListenPorts,
    /// How long an accepted connection may go without authenticating; zero for no limit.
    unauthenticated: Duration,
    /// The open connections counted as an unknown source's when they opened, by remote address.
    unknown_connections: Mutex<HashSet<SocketAddr>>,
}

/// How long an admitted INVITE's key is kept: an INVITE server transaction's life (Timer H, 64 T1, with Timer I).
const INVITE_KEPT: Duration = Duration::from_secs(40);
/// The most INVITE keys kept; past it the expired go, and a new one is not kept while none has (its CANCEL is then
/// counted as a new request, as a stray one is).
const MAX_INVITES_KEPT: usize = 10_000;

/// The keys of the INVITEs admitted in the last [`INVITE_KEPT`], at most [`MAX_INVITES_KEPT`].
#[derive(Default)]
struct AdmittedInvites {
    keys: HashMap<String, Instant>,
}

impl AdmittedInvites {
    fn admit(&mut self, key: String, now: Instant) {
        if !self.keys.contains_key(&key) && self.keys.len() >= MAX_INVITES_KEPT {
            self.keys
                .retain(|_, at| now.saturating_duration_since(*at) < INVITE_KEPT);
            if self.keys.len() >= MAX_INVITES_KEPT {
                return;
            }
        }
        self.keys.insert(key, now);
    }

    fn holds(&self, key: &str, now: Instant) -> bool {
        self.keys
            .get(key)
            .is_some_and(|at| now.saturating_duration_since(*at) < INVITE_KEPT)
    }
}

/// The key of a request's INVITE transaction from its top Via alone, with no copy of the request: the transport and
/// sent-by, and the branch, which a CANCEL and the ACK of a non-2xx answer share with their INVITE (RFC 3261 §9.1,
/// §17.1.1.3).
fn invite_key(request: &Request) -> Option<String> {
    let via = request.top_via_header().ok()?;
    let text = via.value();
    let (sent_by, params) = text.split_once(';')?;
    let branch = params
        .split(';')
        .find_map(|param| param.trim().strip_prefix("branch="))?;
    Some(format!("{}|{}", sent_by.trim().to_ascii_lowercase(), branch.trim()))
}

/// A request outside a dialog or transaction this side has, which the rate and the transaction cap count: one with no
/// To tag, or one whose Call-ID and tags `known.dialog` does not know (SEC-COM-83); a CANCEL only when `known.invite`
/// has no INVITE transaction it cancels, and an ACK only when neither knows it (the ACK of a 2xx is in a dialog, of
/// another final answer in the INVITE's transaction). A To tag, a branch and a Call-ID are the sender's to write, so
/// none of them alone lets a request past; the tag test is only the fast path before the lookup.
fn is_new_request(message: &SipMessage, known: &Known<'_>) -> bool {
    let SipMessage::Request(request) = message else {
        return false;
    };
    match request.method {
        Method::Cancel => !(known.invite)(request),
        Method::Ack => !(known.dialog)(request) && !(known.invite)(request),
        _ => {
            let tagged = request.to_header().is_ok_and(|to| to.value().contains(";tag="));
            !tagged || !(known.dialog)(request)
        }
    }
}

/// What [`is_new_request`] asks of the endpoint: whether a request is in a dialog it has, and whether it names an
/// INVITE server transaction running (by its Via branch and sender).
struct Known<'a> {
    dialog: &'a dyn Fn(&Request) -> bool,
    invite: &'a dyn Fn(&Request) -> bool,
}

impl BlockInspector {
    /// Whether a new request from `ip` still has room beside what all unknown sources sent ([`Strangers`]) and the
    /// `running` transactions; a known source always has. The source is looked up only when there is no room for a
    /// stranger.
    fn room_for(&self, message: &SipMessage, ip: IpAddr, running: usize, now: Instant) -> bool {
        let Some(strangers) = &self.strangers else {
            return true;
        };
        let invite = matches!(message, SipMessage::Request(request) if request.method == Method::Invite);
        let most = lock(&self.gate).limits().max_transactions;
        (room_for_strangers(running, most) && lock(strangers).admit(invite, now)) || self.source_known(ip)
    }

    /// Whether `ip` is known (SEC-COM-26): a trunk's address, a phone's binding from it, or a connection from it that
    /// authenticated.
    fn source_known(&self, ip: IpAddr) -> bool {
        known_source(
            &self.authenticated,
            &self.inner,
            self.phones.as_ref().map(|(registrar, _)| registrar),
            ip,
        )
    }

    /// Whether this side has the dialog `request` names by its Call-ID and both tags.
    fn has_dialog(&self, request: &Request) -> bool {
        let Some(dialogs) = self.dialogs.get().and_then(std::sync::Weak::upgrade) else {
            return false;
        };
        rsipstack::dialog::DialogId::try_from((request, TransactionRole::Server))
            .is_ok_and(|id| dialogs.get_dialog(&id).is_some())
    }

    /// Whether this inspector let through, within [`INVITE_KEPT`], the INVITE `request`'s Via names: the one a
    /// CANCEL cancels, or a non-2xx ACK acknowledges. O(1), with no copy of the request or of the running
    /// transactions.
    fn has_invite(&self, request: &Request, now: Instant) -> bool {
        invite_key(request).is_some_and(|key| lock(&self.invites).holds(&key, now))
    }
}

#[async_trait::async_trait]
impl TransportEventInspector for BlockInspector {
    async fn handle(&self, event: TransportEvent) -> Option<TransportEvent> {
        match &event {
            TransportEvent::Incoming(message, _, from) => {
                let Ok(addr) = from.get_socketaddr() else {
                    return Some(event);
                };
                let now = Instant::now();
                if lock(&self.guard).is_blocked(addr.ip(), now) {
                    return None;
                }
                let known = Known {
                    dialog: &|request| self.has_dialog(request),
                    invite: &|request| self.has_invite(request, now),
                };
                if is_new_request(message, &known) {
                    let running = self
                        .endpoint
                        .get()
                        .and_then(std::sync::Weak::upgrade)
                        .map(|e| e.get_stats().running_transactions)
                        .unwrap_or(0);
                    match lock(&self.gate).admit(addr.ip(), running, now) {
                        Admit::Pass => {}
                        Admit::RateLimited => {
                            tracing::debug!("SIP: {} sends past its rate, dropped", addr.ip());
                            return None;
                        }
                        Admit::Busy => {
                            tracing::warn!("SIP: {running} transactions running, a new request from {addr} dropped");
                            return None;
                        }
                    }
                    if !self.room_for(message, addr.ip(), running, now) {
                        tracing::debug!(
                            "SIP: {} is not known and strangers have their share, dropped",
                            addr.ip()
                        );
                        return None;
                    }
                }
                // an INVITE let through: its CANCEL and non-2xx ACK will name it
                if let SipMessage::Request(request) = message {
                    if request.method == Method::Invite {
                        if let Some(key) = invite_key(request) {
                            lock(&self.invites).admit(key, now);
                        }
                    }
                }
            }
            TransportEvent::New(connection) if connection.is_reliable() => {
                let source = remote_ip(connection);
                let known = source.is_some_and(|ip| self.source_known(ip));
                // the gate's count of unknown sources' connections goes down with the same connection's close
                if let (false, Some(remote)) = (known, remote_addr(connection)) {
                    lock(&self.unknown_connections).insert(remote);
                }
                if !lock(&self.gate).connection_opened(source, known) {
                    tracing::warn!("SIP: too many connections, {} closed", connection.get_addr());
                    let connection = connection.clone();
                    tokio::spawn(async move {
                        let _ = connection.close().await;
                    });
                } else if self.accepted(connection) && !self.unauthenticated.is_zero() {
                    self.close_unless_authenticated(connection.clone());
                }
            }
            TransportEvent::Closed(connection) if connection.is_reliable() => {
                let mut known = true;
                if let Some(remote) = remote_addr(connection) {
                    lock(&self.authenticated).remove(&remote);
                    known = !lock(&self.unknown_connections).remove(&remote);
                }
                lock(&self.gate).connection_closed(remote_ip(connection), known);
                if let Some((registrar, events)) = &self.phones {
                    phones::connection_closed(registrar, events, connection);
                }
            }
            _ => {}
        }
        Some(event)
    }
}

/// Whether `request`'s Contact names a transport other than UDP (`;transport=tcp`, `tls`, `ws`, `wss`, `sctp`, or a
/// `sips:` URI), for a request that came over UDP (SEC-COM-84).
fn contact_transport_differs(request: &Request) -> bool {
    header_values(&request.headers, "Contact").iter().any(|contact| {
        let lower = contact.to_ascii_lowercase();
        let uri = match lower.split_once('<') {
            Some((_, rest)) => rest.split('>').next().unwrap_or_default(),
            None => lower.as_str(),
        };
        uri.trim().starts_with("sips:")
            || uri
                .split(';')
                .skip(1)
                .filter_map(|param| param.trim().strip_prefix("transport="))
                .any(|transport| transport.trim() != "udp")
    })
}

/// The address a stream connection is from.
fn remote_ip(connection: &SipConnection) -> Option<IpAddr> {
    remote_addr(connection).map(|addr| addr.ip())
}

/// The address and port a stream connection is from.
fn remote_addr(connection: &SipConnection) -> Option<SocketAddr> {
    connection
        .get_remote_addr()
        .and_then(|remote| remote.get_socketaddr().ok())
}

/// Whether `ip` is a known source (SEC-COM-26): one a connection authenticated from, a phone's binding's, or a trunk's
/// address or inbound range.
fn known_source(
    authenticated: &Authenticated,
    inner: &std::sync::OnceLock<std::sync::Weak<Inner>>,
    registrar: Option<&Arc<Mutex<Registrar>>>,
    ip: IpAddr,
) -> bool {
    // by the source as the gate counts it (an IPv6 /64 is one), so a known phone's neighbours in its /64 are known too
    let key = crate::guard::source_key(ip);
    lock(authenticated)
        .iter()
        .any(|addr| crate::guard::source_key(addr.ip()) == key)
        || registrar.is_some_and(|registrar| lock(registrar).has_flow_from(ip))
        || inner
            .get()
            .and_then(std::sync::Weak::upgrade)
            .is_some_and(|inner| inner.trunk_address(ip))
}

impl BlockInspector {
    /// Whether `connection` was accepted by one of this side's listeners (its local port is a listener's, one opened
    /// later included), not dialed by this side.
    fn accepted(&self, connection: &SipConnection) -> bool {
        connection
            .get_addr()
            .get_socketaddr()
            .is_ok_and(|local| moqui_lib::sync::read(&self.listen_ports).contains(&local.port()))
    }

    /// Close `connection` after [`Self::unauthenticated`] unless a request on it authenticated by then, or its source
    /// is a trunk's (SEC-COM-26): a connection that sends nothing but keepalives holds no slot for long.
    fn close_unless_authenticated(&self, connection: SipConnection) {
        let authenticated = Arc::clone(&self.authenticated);
        let inner = Arc::clone(&self.inner);
        let wait = self.unauthenticated;
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            let Some(remote) = remote_addr(&connection) else {
                return;
            };
            let trunk = inner
                .get()
                .and_then(std::sync::Weak::upgrade)
                .is_some_and(|inner| inner.trunk_address(remote.ip()));
            if trunk || lock(&authenticated).contains(&remote) {
                return;
            }
            tracing::info!("SIP: the connection from {remote} authenticated nothing in {wait:?}; closed");
            let _ = connection.close().await;
        });
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// How long a re-INVITE of this side waits for an INVITE of the other side to be acknowledged; an ACK takes one trip.
const PENDING_INVITE_WAIT: Duration = Duration::from_secs(2);

fn sip_err(err: impl std::fmt::Display) -> String {
    err.to_string()
}

/// Whether `ip` is `entry` (an address or a CIDR range).
/// A range wider than /8 (IPv4) or /32 (IPv6), `0.0.0.0/0` and `::/0` among them, matches nothing: it would take calls
/// from most of the internet without a digest. The voice services refuse such an entry when it is saved.
fn matches_address(ip: IpAddr, entry: &str) -> bool {
    let Some((net, bits)) = inbound_range(entry) else {
        return false;
    };
    match (ip, net) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            let mask = u32::MAX << (32 - bits);
            u32::from(a) & mask == u32::from(b) & mask
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            let mask = u128::MAX << (128 - bits);
            u128::from(a) & mask == u128::from(b) & mask
        }
        _ => false,
    }
}

/// An `inbound` entry as an address and prefix length, or `None` when it is not one or is too wide.
pub fn inbound_range(entry: &str) -> Option<(IpAddr, u32)> {
    let entry = entry.trim();
    let (net, bits) = match entry.split_once('/') {
        Some((net, bits)) => (net, Some(bits.trim().parse::<u32>().ok()?)),
        None => (entry, None),
    };
    let net = net.trim().parse::<IpAddr>().ok()?;
    let (most, least) = match net {
        IpAddr::V4(_) => (32, MIN_V4_PREFIX),
        IpAddr::V6(_) => (128, MIN_V6_PREFIX),
    };
    let bits = bits.unwrap_or(most);
    (least..=most).contains(&bits).then_some((net, bits))
}

fn header_values(headers: &rsipstack::sip::Headers, name: &str) -> Vec<String> {
    headers
        .iter()
        .filter(|h| h.name().eq_ignore_ascii_case(name))
        .map(|h| h.value().to_string())
        .collect()
}

/// The target of a REFER's `Refer-To` (a blind transfer): the user part of its SIP or tel URI, a username or a number;
/// `None` for one with `Replaces` (an attended transfer, not taken) or no user.
pub fn refer_target(value: &str) -> Option<String> {
    let target = rsipstack::sip::event_packages::parse_refer_to(value);
    if target.replaces.is_some() {
        return None;
    }
    let uri = target.uri.trim();
    let rest = ["sips:", "sip:", "tel:"]
        .iter()
        .find_map(|scheme| {
            uri.get(..scheme.len())
                .filter(|s| s.eq_ignore_ascii_case(scheme))
                .map(|_| &uri[scheme.len()..])
        })
        .unwrap_or(uri);
    let user = rest.split(['@', ';', '?']).next().unwrap_or("").trim();
    (!user.is_empty()).then(|| user.to_string())
}

fn user_of(uri: &Uri) -> String {
    uri.auth.as_ref().map(|a| a.user.clone()).unwrap_or_default()
}

/// Whether a digest answer's `uri` is the request's Request-URI (RFC 7616 §3.4.6): the same text in any case, or the
/// same URI once parsed, so how a client writes it does not matter.
pub(crate) fn uri_matches(answer: &str, request: &Uri) -> bool {
    let answer = answer.trim();
    answer.eq_ignore_ascii_case(&request.to_string()) || Uri::try_from(answer).is_ok_and(|parsed| parsed == *request)
}

fn status_code(code: u16) -> StatusCode {
    StatusCode::from(code)
}

/// The SIP UDP socket, answering a phone's STUN Binding keepalive (RFC 5626 §4.4.2, [`crate::stun`]) itself and handing
/// every other datagram to the SIP stack.
struct StunAnswering(tokio::net::UdpSocket);

#[async_trait::async_trait]
impl rsipstack::platform::net::UdpSocket for StunAnswering {
    async fn recv_from(&self, buf: &mut [u8]) -> rsipstack::Result<(usize, SocketAddr)> {
        loop {
            let (len, from) = self.0.recv_from(buf).await?;
            match crate::stun::binding_response(&buf[..len], from) {
                Some(answer) => {
                    if let Err(err) = self.0.send_to(&answer, from).await {
                        tracing::debug!("SIP UDP: the STUN keepalive answer to {from} was not sent: {err}");
                    }
                }
                None => return Ok((len, from)),
            }
        }
    }

    async fn send_to(&self, buf: &[u8], addr: SocketAddr) -> rsipstack::Result<usize> {
        Ok(self.0.send_to(buf, addr).await?)
    }

    fn local_addr(&self) -> rsipstack::Result<SocketAddr> {
        Ok(self.0.local_addr()?)
    }
}

impl Ua {
    /// Binds the listeners that are set and starts serving them. Each binds on its own (plans/archive/Runtime-Config.md RC8):
    /// one that does not is left closed and named in [`Ua::failed`], and the others serve; the start fails only when
    /// none of those set binds (or none is set). They open as [`Ua::open_missing`] opens one later (RC11-d), on the
    /// endpoint once it serves.
    pub async fn start(config: UaConfig, events: mpsc::UnboundedSender<UaEvent>) -> Result<Ua, String> {
        crate::install_crypto();
        let stop = CancellationToken::new();
        let transport_layer = TransportLayer::new(stop.child_token());
        transport_layer.set_tls_config(TlsConfig {
            ca_certs: config.ca_pem.clone(),
            ..Default::default()
        });
        let guard = Arc::new(Mutex::new(SourceGuard::new(config.guard)));
        let user_agent = if config.user_agent.is_empty() {
            "Moqui"
        } else {
            &config.user_agent
        };
        let endpoint_slot = Arc::new(std::sync::OnceLock::new());
        let dialogs_slot = Arc::new(std::sync::OnceLock::new());
        let inner_slot: Arc<std::sync::OnceLock<std::sync::Weak<Inner>>> = Arc::new(std::sync::OnceLock::new());
        let authenticated: Authenticated = Arc::default();
        let listen_ports: ListenPorts = Arc::default();
        let phones = config.registrar.as_ref().map(Phones::new);
        let endpoint: Endpoint = EndpointBuilder::new()
            .with_user_agent(user_agent)
            .with_transport_layer(transport_layer)
            .with_cancel_token(stop.child_token())
            .with_transport_inspector(Box::new(BlockInspector {
                guard: Arc::clone(&guard),
                gate: Arc::new(Mutex::new(RequestGate::new(config.limits))),
                strangers: (config.limits.rate > 0.0).then(|| Mutex::new(Strangers::new(Instant::now()))),
                endpoint: Arc::clone(&endpoint_slot),
                dialogs: Arc::clone(&dialogs_slot),
                phones: phones.as_ref().map(|p| (Arc::clone(&p.registrar), events.clone())),
                invites: Mutex::default(),
                authenticated: Arc::clone(&authenticated),
                inner: Arc::clone(&inner_slot),
                listen_ports: Arc::clone(&listen_ports),
                unauthenticated: Duration::from_secs(config.limits.unauthenticated_seconds),
                unknown_connections: Mutex::default(),
            }))
            .build();
        let mut incoming = endpoint.incoming_transactions().map_err(sip_err)?;
        let endpoint_inner = endpoint.inner.clone();
        let _ = endpoint_slot.set(Arc::downgrade(&endpoint_inner));
        serve_endpoint(Arc::clone(&endpoint_inner)).await;
        let inner = Arc::new(Inner {
            dialogs: Arc::new(DialogLayer::new(endpoint_inner.clone())),
            endpoint: endpoint_inner,
            events,
            trunks: Mutex::new(HashMap::new()),
            legs: Mutex::new(HashMap::new()),
            early: Mutex::new(HashMap::new()),
            guard,
            nonces: Mutex::new(NonceBook::new(
                if config.realm.is_empty() {
                    "moqui"
                } else {
                    &config.realm
                },
                NONCE_SECONDS,
            )),
            device_realms: Mutex::new(HashMap::new()),
            refuse_md5: config.refuse_md5,
            bound: Mutex::default(),
            udp_set: config.udp,
            tcp_set: config.tcp,
            tls_handshake: config.tls_handshake.unwrap_or(TLS_HANDSHAKE),
            listen_ports,
            opening: tokio::sync::Mutex::new(()),
            public_host: config.public_host.filter(|h| !h.trim().is_empty()),
            stop: stop.clone(),
            phones,
            trunk_ping: config.trunk_ping.filter(|d| !d.is_zero()).unwrap_or(TRUNK_PING),
            resolver: config.resolver.unwrap_or_else(|| Arc::new(SystemResolver::default())),
            ca_pem: config.ca_pem,
            tls_flows: Mutex::new(HashMap::new()),
            authenticated,
            failed: Mutex::default(),
        });
        let _ = dialogs_slot.set(Arc::downgrade(&inner.dialogs));
        let _ = inner_slot.set(Arc::downgrade(&inner));
        let ua = Ua { inner };
        let failed = ua.open_missing(config.tls).await;
        if ua.bound() == Bound::default() {
            ua.shutdown();
            return Err(if failed.is_empty() {
                "no SIP listener is set".to_string()
            } else {
                failed.join("; ")
            });
        }
        phones::sweep(&ua.inner);
        {
            let inner = Arc::clone(&ua.inner);
            tokio::spawn(async move {
                loop {
                    let tx = tokio::select! {
                        tx = incoming.recv() => tx,
                        _ = inner.stop.cancelled() => None,
                    };
                    let Some(tx) = tx else { break };
                    let inner = Arc::clone(&inner);
                    tokio::spawn(async move { inner.incoming(tx).await });
                }
            });
        }
        Ok(ua)
    }

    /// Opens each listener set that is not open (plans/archive/Runtime-Config.md RC11-d): UDP and TCP as [`UaConfig`] set them,
    /// and TLS at `tls`, its address with its certificate chain and key (PEM), which the host reads again each time,
    /// so a certificate added later opens it. Each opens on its own and is served on the running endpoint at once, as
    /// at the start, so calls, phones' bindings and trunk registrations go on; a TCP or TLS listener's port counts as
    /// accepted before it takes its first connection, so one that authenticates nothing is closed in time (SEC-COM-26).
    /// The listeners set that are still not open, each with why, which [`Ua::failed`] answers from now on.
    pub async fn open_missing(&self, tls: Option<(SocketAddr, Vec<u8>, Vec<u8>)>) -> Vec<String> {
        let inner = &self.inner;
        let _one = inner.opening.lock().await;
        let open = self.bound();
        let layer = &inner.endpoint.transport_layer;
        let mut failed = Vec::new();
        if let (Some(addr), None) = (inner.udp_set, open.udp) {
            match udp_transport(addr, &inner.stop).await {
                Ok((udp, at)) => {
                    // listed (outbound UDP takes it), then a TCP listener opened before it listed again after it, as at
                    // the start: rsipstack takes the first listener for the Via, Record-Route and Contact of what it
                    // sends with no transport of its own, an INVITE over UDP among them. The list goes [TCP, UDP],
                    // [UDP], [UDP, TCP], never empty for a request made meanwhile; then served
                    layer.add_transport(SipConnection::Udp(udp.clone()));
                    if let Some(tcp) = open.tcp {
                        if let Ok(tcp) = TcpListenerConnection::new(tcp, None).await {
                            layer.del_transport(tcp.get_addr());
                            layer.add_transport(SipConnection::TcpListener(tcp));
                        }
                    }
                    layer.inner.serve_connection(SipConnection::Udp(udp));
                    lock(&inner.bound).udp = Some(at);
                }
                Err(err) => failed.push(err),
            }
        }
        if let (Some(addr), None) = (inner.tcp_set, open.tcp) {
            match tcp_transport(addr, layer, &inner.listen_ports).await {
                Ok(at) => lock(&inner.bound).tcp = Some(at),
                Err(err) => failed.push(err),
            }
        }
        if let (Some((addr, cert, key)), None) = (tls, open.tls) {
            match tls_transport(addr, &cert, &key).await {
                Ok((listener, acceptor, at)) => {
                    moqui_lib::sync::write(&inner.listen_ports).push(at.port());
                    tokio::spawn(accept_tls(
                        listener,
                        acceptor,
                        at,
                        Arc::downgrade(&inner.endpoint),
                        inner.tls_handshake,
                        inner.stop.child_token(),
                    ));
                    lock(&inner.bound).tls = Some(at);
                }
                Err(err) => failed.push(err),
            }
        }
        lock(&inner.failed).clone_from(&failed);
        failed
    }

    pub fn bound(&self) -> Bound {
        *lock(&self.inner.bound)
    }

    /// The listeners set that did not bind at the last try (the start or [`Ua::open_missing`]), each with why: the
    /// others serve without them.
    pub fn failed(&self) -> Vec<String> {
        lock(&self.inner.failed).clone()
    }

    /// Replaces the trunks: their registrations start over, a trunk left out stops (and unregisters). A trunk whose
    /// host does not resolve is logged and kept: its registration or pings say it failed, and the others load.
    pub async fn set_trunks(&self, trunks: Vec<TrunkConfig>) {
        let mut entries = HashMap::new();
        for mut trunk in trunks {
            if self.inner.refuse_md5 {
                trunk.credentials.refuse_md5();
            }
            let targets = self.inner.resolve(&trunk).await;
            if targets.is_empty() {
                tracing::warn!("SIP trunk {} ({}) did not resolve", trunk.id, trunk.host);
            }
            let stop = self.inner.stop.child_token();
            let (ended_tx, ended) = tokio::sync::oneshot::channel();
            if trunk.register && trunk.has_credentials() {
                let inner = Arc::clone(&self.inner);
                let config = trunk.clone();
                let token = stop.clone();
                tokio::spawn(async move {
                    inner.register_loop(config, token).await;
                    let _ = ended_tx.send(());
                });
            } else {
                // one that does not register is pinged, so it still shows up or down before a call fails
                let inner = Arc::clone(&self.inner);
                let config = trunk.clone();
                let token = stop.clone();
                tokio::spawn(async move {
                    inner.ping_loop(config, token).await;
                    let _ = ended_tx.send(());
                });
            }
            entries.insert(
                trunk.id.clone(),
                TrunkEntry {
                    config: trunk,
                    targets,
                    stop,
                    ended: Some(ended),
                },
            );
        }
        let old = std::mem::replace(&mut *lock(&self.inner.trunks), entries);
        for (_, entry) in old {
            entry.stop.cancel();
        }
    }

    /// Blocks a source until `until` (a block the voice services kept), or clears its block.
    pub fn set_block(&self, source: IpAddr, until: Option<Instant>) {
        lock(&self.inner.guard).set_block(source, until);
    }

    /// The registrar's realms besides the configured one: a REGISTER or INVITE whose domain (the To or From URI's host)
    /// is one of them is challenged in that realm, and its answer checked by the directory for that realm
    /// ([`DeviceDirectory::verify`]). The phones of each realm are kept apart ([`aor_key`]). A realm kept from the list
    /// before keeps its nonces; one no longer listed fails the answers to its challenges.
    pub fn set_device_realms(&self, realms: &[String]) {
        let primary = lock(&self.inner.nonces).realm().to_ascii_lowercase();
        let mut books = lock(&self.inner.device_realms);
        let wanted: Vec<String> = realms
            .iter()
            .map(|realm| realm.trim().trim_end_matches('.').to_ascii_lowercase())
            .filter(|realm| !realm.is_empty() && *realm != primary)
            .collect();
        books.retain(|realm, _| wanted.contains(realm));
        for realm in wanted {
            books
                .entry(realm.clone())
                .or_insert_with(|| NonceBook::new(&realm, NONCE_SECONDS));
        }
    }

    pub fn set_guard_policy(&self, policy: GuardPolicy) {
        lock(&self.inner.guard).set_policy(policy);
    }

    /// Places an outbound call; what happens comes as events for `request.leg`.
    pub fn dial(&self, request: DialRequest) -> Result<(), String> {
        let trunk = lock(&self.inner.trunks)
            .get(&request.trunk)
            .map(|t| (t.config.clone(), t.targets.clone()))
            .ok_or_else(|| format!("no trunk {}", request.trunk))?;
        let (give_up, gave_up) = oneshot::channel();
        lock(&self.inner.legs).insert(
            request.leg.clone(),
            Leg {
                kind: LegKind::Outbound,
                dialog: None,
                give_up: Some(give_up),
                answer: None,
                answered: false,
            },
        );
        let inner = Arc::clone(&self.inner);
        tokio::spawn(async move { inner.outbound(request, trunk.0, trunk.1, gave_up).await });
        Ok(())
    }

    /// Answers an inbound leg that rings (200 with its answer SDP).
    /// An answer that comes before the host's decision reached the leg is kept and sent as it rings.
    pub fn answer(&self, leg: &str) -> Result<(), String> {
        if !lock(&self.inner.legs).contains_key(leg) {
            let mut early = lock(&self.inner.early);
            let now = Instant::now();
            early.retain(|_, at| now.duration_since(*at) < EARLY_TTL);
            if early.len() < MAX_EARLY {
                early.insert(leg.to_string(), now);
            }
            return Ok(());
        }
        self.inner.accept(leg)
    }

    /// Ends a leg from this side: BYE once answered, CANCEL or a refusal before.
    pub fn hangup(&self, leg: &str) {
        let Some(mut entry) = lock(&self.inner.legs).remove(leg) else {
            return;
        };
        let inner = Arc::clone(&self.inner);
        let leg = leg.to_string();
        tokio::spawn(async move {
            match (&entry.kind, entry.answered, entry.dialog.take()) {
                (_, true, Some(dialog)) => {
                    if let Err(err) = dialog.bye().await {
                        tracing::debug!("SIP leg {leg}: BYE failed: {err}");
                    }
                    inner.emit(UaEvent::Ended {
                        leg,
                        reason: EndReason::Hangup,
                    });
                }
                (LegKind::Outbound, false, _) => {
                    // the outbound task cancels and reports the outcome
                    if let Some(give_up) = entry.give_up.take() {
                        let _ = give_up.send(());
                    }
                }
                (LegKind::Inbound, false, Some(dialog)) => {
                    let _ = dialog.reject(Some(StatusCode::BusyHere), None);
                    inner.emit(UaEvent::Ended {
                        leg,
                        reason: EndReason::Hangup,
                    });
                }
                _ => {}
            }
        });
    }

    /// Sends a re-INVITE with a new offer (hold, resume); the other side's answer. While an INVITE of the other side is
    /// not yet acknowledged, rsipstack sends none (RFC 3261 §14.1): that is waited out for up to [`PENDING_INVITE_WAIT`].
    pub async fn reinvite(&self, leg: &str, offer: String) -> Result<Option<String>, String> {
        let dialog = lock(&self.inner.legs)
            .get(leg)
            .and_then(|l| l.dialog.clone())
            .ok_or("noLeg")?;
        let body = offer.into_bytes();
        let started = tokio::time::Instant::now();
        let resp = loop {
            let sent = dialog
                .reinvite(
                    Some(vec![Header::ContentType("application/sdp".into())]),
                    Some(body.clone()),
                )
                .await;
            match sent {
                Err(rsipstack::Error::DialogError(_, _, StatusCode::RequestPending))
                    if started.elapsed() < PENDING_INVITE_WAIT =>
                {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                sent => break sent.map_err(sip_err)?,
            }
        };
        Ok(resp
            .filter(|r| r.status_code.kind() == StatusCodeKind::Successful)
            .map(|r| String::from_utf8_lossy(&r.body).into_owned()))
    }

    /// Lets every trunk go as a trunk taken out of [`Ua::set_trunks`] is, waiting up to `wait` for them: a registered
    /// one's registration is removed (REGISTER with Expires 0) and reported `Unregistered`, a pinged one stops. For an
    /// engine turned off while the server runs (plans/archive/Runtime-Config.md RC8), so a provider sends no more calls to an
    /// address that will not answer; [`Ua::shutdown`] alone leaves the registrations to expire.
    pub async fn unregister_trunks(&self, wait: Duration) {
        let entries: Vec<TrunkEntry> = lock(&self.inner.trunks).drain().map(|(_, entry)| entry).collect();
        let mut ended = Vec::new();
        for mut entry in entries {
            entry.stop.cancel();
            ended.extend(entry.ended.take());
        }
        let all = async move {
            for loop_ended in ended {
                let _ = loop_ended.await;
            }
        };
        if tokio::time::timeout(wait, all).await.is_err() {
            tracing::warn!(
                "SIP: not every trunk's registration was let go within {wait:?}; the rest expire on their own"
            );
        }
    }

    /// Stops the listeners, the registrations and the legs.
    pub fn shutdown(&self) {
        for (_, entry) in lock(&self.inner.trunks).drain() {
            entry.stop.cancel();
        }
        self.inner.stop.cancel();
    }
}

/// Serve `endpoint` on a task of its own, answered once its first poll has claimed the transport's events and served
/// the listeners its transport layer held then: none, since [`Ua::open_missing`] serves each listener itself as it
/// opens, at the start or later, so none is served twice (rsipstack serves its listeners once, as its endpoint starts:
/// `serve_listens`, which 0.8.6 runs within that first poll, before it first waits for an event).
async fn serve_endpoint(endpoint: Arc<EndpointInner>) {
    let (polled, first_polled) = oneshot::channel();
    tokio::spawn(async move {
        let mut serving = std::pin::pin!(endpoint.serve());
        let mut polled = Some(polled);
        let ended = std::future::poll_fn(|cx| {
            let poll = std::future::Future::poll(serving.as_mut(), cx);
            if let Some(polled) = polled.take() {
                let _ = polled.send(());
            }
            poll
        })
        .await;
        if let Err(err) = ended {
            tracing::error!("SIP endpoint stopped: {err}");
        }
    });
    let _ = first_polled.await;
}

/// The UDP listener at `addr`, a phone's STUN keepalive (RFC 5626) answered on its socket before the SIP stack sees it,
/// with the address it bound.
async fn udp_transport(addr: SocketAddr, stop: &CancellationToken) -> Result<(UdpConnection, SocketAddr), String> {
    let socket = tokio::net::UdpSocket::bind(addr)
        .await
        .map_err(|e| format!("SIP UDP {addr}: {e}"))?;
    let socket: Arc<dyn rsipstack::platform::net::UdpSocket> = Arc::new(StunAnswering(socket));
    let udp = UdpConnection::from_socket(socket, None, Some(stop.child_token()))
        .await
        .map_err(|e| format!("SIP UDP {addr}: {e}"))?;
    let at = udp.get_addr().get_socketaddr().unwrap_or(addr);
    Ok((udp, at))
}

/// The TCP listener at `addr` (a port of 0 picked here) opened and served on `layer`, and listed there, with the
/// address it took. rsipstack's `serve_listener` binds it (SO_REUSEADDR, as a tokio listener binds) and answers a port
/// another socket holds, so a busy port is named, as a busy UDP or TLS port is. Its port is in `ports` before it can
/// take a connection, and left out again when it did not bind.
async fn tcp_transport(
    addr: SocketAddr,
    layer: &TransportLayer,
    ports: &std::sync::RwLock<Vec<u16>>,
) -> Result<SocketAddr, String> {
    let addr = free_port(addr).await?;
    let tcp = TcpListenerConnection::new(addr, None)
        .await
        .map_err(|e| format!("SIP TCP {addr}: {e}"))?;
    moqui_lib::sync::write(ports).push(addr.port());
    if let Err(err) = tcp.serve_listener(Arc::clone(&layer.inner)).await {
        let mut ports = moqui_lib::sync::write(ports);
        if let Some(at) = ports.iter().position(|port| *port == addr.port()) {
            ports.remove(at);
        }
        return Err(format!("SIP TCP {addr}: {err}"));
    }
    layer.add_transport(SipConnection::TcpListener(tcp));
    Ok(addr)
}

/// The TLS listener at `addr` with the certificate chain and key `cert` and `key` (PEM), bound, and the address it bound.
async fn tls_transport(
    addr: SocketAddr,
    cert: &[u8],
    key: &[u8],
) -> Result<(tokio::net::TcpListener, tokio_rustls::TlsAcceptor, SocketAddr), String> {
    let acceptor = tls_acceptor(cert, key)?;
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("SIP TLS {addr}: {e}"))?;
    let at = listener.local_addr().map_err(|e| format!("SIP TLS {addr}: {e}"))?;
    Ok((listener, acceptor, at))
}

/// The TLS server settings of the listener: the certificate chain and key, PEM.
fn tls_acceptor(cert: &[u8], key: &[u8]) -> Result<tokio_rustls::TlsAcceptor, String> {
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    let certs = CertificateDer::pem_slice_iter(cert)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("SIP TLS certificate: {e}"))?;
    let key = PrivateKeyDer::from_pem_slice(key).map_err(|e| format!("SIP TLS key: {e}"))?;
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("SIP TLS: {e}"))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| format!("SIP TLS: {e}"))?;
    Ok(tokio_rustls::TlsAcceptor::from(Arc::new(config)))
}

/// Accept TLS clients on `listener` until `stop`: each counted against the handshake slots before its handshake,
/// which must end within `deadline`; then its stream is rsipstack's, as its own TLS listener would hand it over.
async fn accept_tls(
    listener: tokio::net::TcpListener,
    acceptor: tokio_rustls::TlsAcceptor,
    local: SocketAddr,
    endpoint: std::sync::Weak<EndpointInner>,
    deadline: Duration,
    stop: CancellationToken,
) {
    let slots = moqui_lib::source_guard::SourceSlots::new(MAX_TLS_HANDSHAKES, TLS_HANDSHAKES_PER_SOURCE);
    let local = SipAddr {
        r#type: Some(rsipstack::sip::transport::Transport::Tls),
        addr: local.into(),
    };
    loop {
        let (stream, remote) = tokio::select! {
            () = stop.cancelled() => return,
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(err) => {
                    tracing::debug!("SIP TLS accept failed: {err}");
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    continue;
                }
            },
        };
        let Ok(slot) = slots.take(remote.ip()) else {
            tracing::debug!("SIP TLS: a connection from {remote} closed: too many handshakes from there or in all");
            continue;
        };
        let (acceptor, local, endpoint, stop) = (acceptor.clone(), local.clone(), endpoint.clone(), stop.clone());
        tokio::spawn(async move {
            let handshake = tokio::time::timeout(deadline, acceptor.accept(stream)).await;
            drop(slot);
            let tls = match handshake {
                Ok(Ok(tls)) => tls,
                Ok(Err(err)) => {
                    tracing::debug!("SIP TLS handshake from {remote} failed: {err}");
                    return;
                }
                Err(_) => {
                    tracing::debug!("SIP TLS: {remote} did not finish its handshake within {deadline:?}");
                    return;
                }
            };
            let Some(endpoint) = endpoint.upgrade() else { return };
            let remote = SipAddr {
                r#type: Some(rsipstack::sip::transport::Transport::Tls),
                addr: remote.into(),
            };
            match TlsConnection::from_server_stream(tls, local, remote.clone(), Some(stop.child_token())).await {
                Ok(connection) => endpoint.transport_layer.add_connection(SipConnection::Tls(connection)),
                Err(err) => tracing::warn!("SIP TLS connection from {remote} not served: {err}"),
            }
        });
    }
}

/// A port of 0 for the TCP listener is picked here, so its port is known (and counted as a listener's) before
/// rsipstack binds it.
async fn free_port(addr: SocketAddr) -> Result<SocketAddr, String> {
    if addr.port() != 0 {
        return Ok(addr);
    }
    let probe = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("SIP listener {addr}: {e}"))?;
    probe.local_addr().map_err(|e| e.to_string())
}

impl Inner {
    fn emit(&self, event: UaEvent) {
        let _ = self.events.send(event);
    }

    /// Sends an inbound leg's 200 with its answer SDP.
    fn accept(&self, leg: &str) -> Result<(), String> {
        let mut legs = lock(&self.legs);
        let entry = legs.get_mut(leg).ok_or("noLeg")?;
        if entry.answered {
            return Ok(());
        }
        let dialog = entry.dialog.clone().ok_or("noDialog")?;
        let body = entry.answer.clone().unwrap_or_default().into_bytes();
        dialog
            .accept(Some(vec![Header::ContentType("application/sdp".into())]), Some(body))
            .map_err(sip_err)?;
        entry.answered = true;
        Ok(())
    }

    /// The Contact host and port for a transport.
    fn contact(&self, transport: Transport, user: &str) -> String {
        let open = *lock(&self.bound);
        let bound = match transport {
            Transport::Udp => open.udp,
            Transport::Tcp => open.tcp,
            Transport::Tls => open.tls,
        }
        .or(open.udp)
        .or(open.tcp)
        .or(open.tls);
        let port = bound.map(|b| b.port()).unwrap_or(transport.default_port());
        let host = self
            .public_host
            .clone()
            .or_else(|| bound.map(|b| b.ip().to_string()))
            .unwrap_or_else(|| "127.0.0.1".to_string());
        let host = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host
        };
        let user = if user.is_empty() { "moqui" } else { user };
        if transport == Transport::Udp {
            format!("sip:{user}@{host}:{port}")
        } else {
            format!("sip:{user}@{host}:{port};transport={}", transport.param())
        }
    }

    /// The addresses `trunk`'s host resolves to ([`resolve::targets`]); of a number's own trunk the public ones only.
    async fn resolve(&self, trunk: &TrunkConfig) -> Vec<SocketAddr> {
        let mut targets = resolve::targets(&*self.resolver, &trunk.host, trunk.port, trunk.transport).await;
        if trunk.own_number.is_some() {
            targets.retain(|target| !moqui_lib::net::internal_address(target.ip()));
        }
        targets
    }

    /// A trunk's targets, looked up again (its registration and pings do, so they follow its DNS). They replace the
    /// ones kept for its calls and the calls it sends in, while the trunk kept is still this host.
    async fn targets(&self, trunk: &TrunkConfig) -> Vec<SocketAddr> {
        let targets = self.resolve(trunk).await;
        if !targets.is_empty() {
            if let Some(entry) = lock(&self.trunks).get_mut(&trunk.id) {
                let kept = &entry.config;
                if kept.host == trunk.host && kept.port == trunk.port && kept.transport == trunk.transport {
                    entry.targets.clone_from(&targets);
                }
            }
        }
        targets
    }

    /// The connection to `addr`, one of a trunk's targets. UDP goes out of the listener. A TCP or TLS connection is
    /// opened (or the open one used) within [`CONNECT_WAIT`], so a target that does not take it gives way to the next.
    /// TLS names the trunk's host, for SNI and the certificate check, never an SRV target or the address.
    async fn connect(&self, trunk: &TrunkConfig, addr: SocketAddr) -> Result<(SipConnection, SipAddr), String> {
        let target = SipAddr {
            r#type: Some(trunk.transport.sip()),
            addr: addr.into(),
        };
        let open = |c: &SipConnection| c.cancel_token().is_some_and(|t| !t.is_cancelled());
        if trunk.transport == Transport::Tls {
            let key = (addr, resolve::bare(&trunk.host));
            if !lock(&self.tls_flows).get(&key).is_some_and(open) {
                let config = TlsConfig {
                    ca_certs: self.ca_pem.clone(),
                    sni_hostname: Some(key.1.clone()),
                    ..Default::default()
                };
                let connecting = TlsConnection::connect(&target, Some(&config), None, Some(self.stop.child_token()));
                let connection = tokio::time::timeout(CONNECT_WAIT, connecting)
                    .await
                    .map_err(|_| format!("{addr}: no TLS connection in time"))?
                    .map_err(|e| format!("{addr}: {e}"))?;
                let connection = SipConnection::Tls(connection);
                // the transport layer keeps it by its address: the requests to this target go over it
                self.endpoint.transport_layer.add_connection(connection.clone());
                let mut flows = lock(&self.tls_flows);
                flows.retain(|_, c| open(c));
                flows.insert(key, connection);
            }
        }
        let (connection, _) = tokio::time::timeout(CONNECT_WAIT, self.endpoint.transport_layer.lookup(&target, None))
            .await
            .map_err(|_| format!("{addr}: no connection in time"))?
            .map_err(|e| format!("{addr}: {e}"))?;
        Ok((connection, target))
    }

    /// The first of `rest` that connects; the ones that do not are logged and passed.
    async fn connect_next(
        &self,
        trunk: &TrunkConfig,
        rest: &mut std::slice::Iter<'_, SocketAddr>,
    ) -> Result<(SipConnection, SipAddr), String> {
        let mut last = format!("trunk {} has no address", trunk.id);
        for &addr in rest.by_ref() {
            match self.connect(trunk, addr).await {
                Ok(found) => return Ok(found),
                Err(err) => {
                    tracing::warn!("SIP trunk {}: {err}", trunk.id);
                    last = err;
                }
            }
        }
        Err(last)
    }

    // ---------- registration ----------

    async fn register_loop(self: Arc<Self>, trunk: TrunkConfig, stop: CancellationToken) {
        let call_id = format!("{}@moqui", random_text(16));
        let mut seq = 0u32;
        let mut failures = 0u32;
        loop {
            let outcome = self.register_once(&trunk, &call_id, &mut seq, REGISTER_EXPIRES).await;
            // a loop that set_trunks replaced while its REGISTER was on its way tells nothing: the new loop does
            if stop.is_cancelled() {
                break;
            }
            let wait = match outcome {
                Ok(expires) => {
                    failures = 0;
                    self.emit(UaEvent::TrunkStatus {
                        trunk: trunk.id.clone(),
                        state: TrunkState::Registered,
                    });
                    Duration::from_secs(u64::from(expires.max(30)) * 4 / 5)
                }
                Err(err) => {
                    failures += 1;
                    tracing::warn!("SIP trunk {} did not register: {err}", trunk.id);
                    self.emit(UaEvent::TrunkStatus {
                        trunk: trunk.id.clone(),
                        state: TrunkState::Failed(err),
                    });
                    (Duration::from_secs(5) * 2u32.saturating_pow(failures.min(8))).min(MAX_BACKOFF)
                }
            };
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = stop.cancelled() => break,
            }
        }
        // a trunk taken out: let the registration go. One kept by set_trunks (the same id, loaded again) is left to
        // its new loop, which registers it again: a REGISTER with expires 0 here would remove that binding too, and an
        // `Unregistered` after the new loop's answer would show a working trunk as down.
        let kept = lock(&self.trunks).get(&trunk.id).is_some_and(|entry| {
            let new = &entry.config;
            new.register
                && new.host == trunk.host
                && new.port == trunk.port
                && new.transport == trunk.transport
                && new.credentials.username == trunk.credentials.username
        });
        if !self.stop.is_cancelled() && !kept {
            let _ = tokio::time::timeout(
                Duration::from_secs(5),
                self.register_once(&trunk, &call_id, &mut seq, 0),
            )
            .await;
            self.emit(UaEvent::TrunkStatus {
                trunk: trunk.id.clone(),
                state: TrunkState::Unregistered,
            });
        }
    }

    /// Pings a trunk that does not register with OPTIONS: its status (reachable, or failed with why once
    /// [`PING_FAILURES`] pings in a row had no answer) is told when it changes, and again every ten pings.
    async fn ping_loop(self: Arc<Self>, trunk: TrunkConfig, stop: CancellationToken) {
        let call_id = format!("{}@moqui", random_text(16));
        let mut seq = 0u32;
        let mut last: Option<TrunkState> = None;
        let mut unchanged = 0u32;
        let mut failures = 0u32;
        let wait = PING_WAIT.min(self.trunk_ping / 2);
        loop {
            let state = match tokio::time::timeout(wait, self.ping_once(&trunk, &call_id, &mut seq)).await {
                Ok(Ok(())) => TrunkState::Reachable,
                Ok(Err(err)) => TrunkState::Failed(format!("no answer to OPTIONS: {err}")),
                Err(_) => TrunkState::Failed("no answer to OPTIONS in time".to_string()),
            };
            // a loop that set_trunks replaced tells nothing: the new loop does
            if stop.is_cancelled() {
                break;
            }
            failures = if matches!(state, TrunkState::Failed(_)) {
                failures + 1
            } else {
                0
            };
            unchanged += 1;
            if (failures == 0 || failures >= PING_FAILURES) && (last.as_ref() != Some(&state) || unchanged >= 10) {
                if let TrunkState::Failed(err) = &state {
                    if last.as_ref() != Some(&state) {
                        tracing::warn!("SIP trunk {}: {err}", trunk.id);
                    }
                }
                self.emit(UaEvent::TrunkStatus {
                    trunk: trunk.id.clone(),
                    state: state.clone(),
                });
                last = Some(state);
                unchanged = 0;
            }
            tokio::select! {
                _ = tokio::time::sleep(self.trunk_ping) => {}
                _ = stop.cancelled() => break,
            }
        }
    }

    /// One OPTIONS to a trunk: any final answer (a 405 or a challenge too) is the server answering.
    /// A target that does not take a connection gives way to the next; one that takes it is pinged.
    async fn ping_once(&self, trunk: &TrunkConfig, call_id: &str, seq: &mut u32) -> Result<(), String> {
        let targets = self.targets(trunk).await;
        let (connection, target) = self.connect_next(trunk, &mut targets.iter()).await?;
        let domain = trunk.domain();
        let user = if trunk.credentials.username.is_empty() {
            "moqui"
        } else {
            trunk.credentials.username.as_str()
        };
        let request_uri = format!("sip:{domain}");
        let ours: Uri = Uri::try_from(format!("sip:{user}@{domain}").as_str()).map_err(sip_err)?;
        *seq += 1;
        let via = self
            .endpoint
            .get_via(Some(connection.get_addr().clone()), None)
            .map_err(sip_err)?;
        let from = rsipstack::sip::typed::From {
            display_name: None,
            uri: ours.clone(),
            params: vec![],
        }
        .with_tag(make_tag());
        let to = rsipstack::sip::typed::To {
            display_name: None,
            uri: Uri::try_from(request_uri.as_str()).map_err(sip_err)?,
            params: vec![],
        };
        let request = self.endpoint.make_request(
            Method::Options,
            Uri::try_from(request_uri.as_str()).map_err(sip_err)?,
            via,
            from,
            to,
            *seq,
            Some(call_id.to_string().into()),
        );
        self.send_request(request, &target).await.map(|_| ())
    }

    /// One REGISTER (answering one challenge); the expiry the registrar granted. The trunk's targets are tried in
    /// order: the next one when a target takes no connection, gives no answer in time or answers 503 (RFC 3263 §4.3).
    async fn register_once(
        &self,
        trunk: &TrunkConfig,
        call_id: &str,
        seq: &mut u32,
        expires: u32,
    ) -> Result<u32, String> {
        let targets = self.targets(trunk).await;
        let mut last = format!("trunk {} has no address", trunk.id);
        for &addr in &targets {
            match self.register_at(trunk, addr, call_id, seq, expires).await {
                Ok(granted) => return Ok(granted),
                Err(Miss::Unreachable(err)) => {
                    tracing::warn!("SIP trunk {}: {addr}: {err}", trunk.id);
                    last = err;
                }
                Err(Miss::Refused(err)) => return Err(err),
            }
        }
        Err(last)
    }

    /// One REGISTER to one of a trunk's targets.
    async fn register_at(
        &self,
        trunk: &TrunkConfig,
        addr: SocketAddr,
        call_id: &str,
        seq: &mut u32,
        expires: u32,
    ) -> Result<u32, Miss> {
        let (connection, target) = self.connect(trunk, addr).await.map_err(Miss::Unreachable)?;
        let domain = trunk.domain();
        let user = &trunk.credentials.username;
        let request_uri = format!("sip:{domain}");
        let aor: Uri = Uri::try_from(format!("sip:{user}@{domain}").as_str()).map_err(sip_err)?;
        let contact = self.contact(trunk.transport, user);
        let tag = make_tag();
        let mut authorization: Option<(bool, String)> = None;
        for _attempt in 0..2 {
            *seq += 1;
            let via = self
                .endpoint
                .get_via(Some(connection.get_addr().clone()), None)
                .map_err(sip_err)?;
            let from = rsipstack::sip::typed::From {
                display_name: None,
                uri: aor.clone(),
                params: vec![],
            }
            .with_tag(tag.clone());
            let to = rsipstack::sip::typed::To {
                display_name: None,
                uri: aor.clone(),
                params: vec![],
            };
            let mut request = self.endpoint.make_request(
                Method::Register,
                Uri::try_from(request_uri.as_str()).map_err(sip_err)?,
                via,
                from,
                to,
                *seq,
                Some(call_id.to_string().into()),
            );
            request.headers.push(Header::Contact(format!("<{contact}>").into()));
            request.headers.push(Header::Expires(expires.to_string().into()));
            if let Some((proxy, value)) = &authorization {
                request.headers.push(if *proxy {
                    Header::ProxyAuthorization(value.clone().into())
                } else {
                    Header::Authorization(value.clone().into())
                });
            }
            let resp = self.send_request(request, &target).await.map_err(Miss::Unreachable)?;
            let code = u16::from(resp.status_code.clone());
            match code {
                200..=299 => return Ok(granted_expires(&resp).unwrap_or(expires)),
                401 | 407 if authorization.is_none() => {
                    let value = answer_challenge(&resp, &trunk.credentials, "REGISTER", &request_uri)?;
                    authorization = Some((code == 407, value));
                }
                _ => {
                    let why = format!("the registrar answered {code} {}", resp.status_code);
                    // a 503 is this target's: another of the trunk's may take the registration
                    return Err(if code == 503 {
                        Miss::Unreachable(why)
                    } else {
                        Miss::Refused(why)
                    });
                }
            }
        }
        Err(Miss::Refused("the registrar refused the credentials".to_string()))
    }

    /// Sends a request outside a dialog and waits for its final answer.
    async fn send_request(&self, request: Request, target: &SipAddr) -> Result<Response, String> {
        let key = TransactionKey::from_request(&request, TransactionRole::Client).map_err(sip_err)?;
        let mut tx = Transaction::new_client(key, request, self.endpoint.clone(), None);
        tx.destination = Some(target.clone());
        tx.send().await.map_err(sip_err)?;
        let wait = async {
            while let Some(message) = tx.receive().await {
                if let SipMessage::Response(resp) = message {
                    if resp.status_code.kind() != StatusCodeKind::Provisional {
                        return Some(resp);
                    }
                }
            }
            None
        };
        match tokio::time::timeout(REGISTER_WAIT, wait).await {
            Ok(Some(resp)) => Ok(resp),
            Ok(None) => Err("no answer".to_string()),
            Err(_) => Err("no answer in time".to_string()),
        }
    }

    // ---------- outbound ----------

    async fn outbound(
        self: Arc<Self>,
        request: DialRequest,
        trunk: TrunkConfig,
        targets: Vec<SocketAddr>,
        mut gave_up: oneshot::Receiver<()>,
    ) {
        let leg = request.leg.clone();
        let reason = match self.place(&request, &trunk, &targets, &mut gave_up).await {
            Ok(None) => return,
            Ok(Some(reason)) => reason,
            Err(err) => {
                tracing::warn!("SIP leg {leg} to trunk {} failed: {err}", trunk.id);
                EndReason::Failed(None)
            }
        };
        lock(&self.legs).remove(&leg);
        self.emit(UaEvent::Ended { leg, reason });
    }

    /// Sends the INVITE (and once more with credentials) and follows it to its outcome: `None` once answered (the
    /// dialog's watcher reports its end), else how it ended. The trunk's targets are tried in order (RFC 3263 §4.3): the
    /// next one when a target takes no connection, or before anything rang and before the race has an outcome, when
    /// the INVITE could not be sent, had no answer at all, or was answered 503.
    async fn place(
        self: &Arc<Self>,
        request: &DialRequest,
        trunk: &TrunkConfig,
        targets: &[SocketAddr],
        gave_up: &mut oneshot::Receiver<()>,
    ) -> Result<Option<EndReason>, String> {
        let mut rest = targets.iter();
        let (_, mut target) = self.connect_next(trunk, &mut rest).await?;
        let domain = trunk.domain();
        // the Request-URI names the trunk's host and port: a CANCEL goes where it points
        let callee = Uri::try_from(trunk.uri(&request.to).as_str()).map_err(sip_err)?;
        let caller = Uri::try_from(format!("sip:{}@{domain}", request.from).as_str()).map_err(sip_err)?;
        let contact = Uri::try_from(self.contact(trunk.transport, &request.from).as_str()).map_err(sip_err)?;
        let call_id = format!("{}@moqui", random_text(20));
        let mut race = Race::new(Instant::now(), request.ring_timeout);
        let mut authorization: Option<Header> = None;
        // the host's hangup, once (a oneshot is not polled again after it fired)
        let mut given_up = false;
        // a display name or header value goes into the INVITE as it is: one with a line break or a quote could add
        // headers of its own (a P-Asserted-Identity the provider trusts), so they are cleaned first
        let display_name = request.from_name.as_deref().map(display_name).filter(|n| !n.is_empty());
        // one INVITE, and once more with credentials, for each target
        let mut attempts = 0;
        while attempts < 2 {
            attempts += 1;
            let mut headers: Vec<Header> = request
                .headers
                .iter()
                .filter(|(name, value)| header_safe(name, value))
                .map(|(name, value)| Header::Other(name.clone(), value.clone()))
                .collect();
            if let Some(auth) = &authorization {
                headers.push(auth.clone());
            }
            let option = InviteOption {
                caller_display_name: display_name.clone(),
                caller: caller.clone(),
                callee: callee.clone(),
                destination: Some(target.clone()),
                content_type: Some("application/sdp".to_string()),
                offer: Some(request.offer.clone().into_bytes()),
                contact: contact.clone(),
                headers: Some(headers),
                call_id: Some(call_id.clone()),
                ..Default::default()
            };
            let (states_tx, states) = self.dialogs.new_dialog_state_channel();
            let (dialog, handle) = self.dialogs.do_invite_async(option, states_tx).map_err(sip_err)?;
            if let Some(entry) = lock(&self.legs).get_mut(&request.leg) {
                entry.dialog = Some(dialog.clone());
            }
            let ringing = Arc::new(Mutex::new(false));
            let watcher = self.watch_early(request.leg.clone(), states, Arc::clone(&ringing));
            let mut handle = handle;
            let result = loop {
                let deadline = tokio::time::Instant::from_std(race.deadline());
                tokio::select! {
                    result = &mut handle => break result,
                    _ = &mut *gave_up, if !given_up => {
                        given_up = true;
                        if race.cancel() == race::Action::Cancel {
                            let _ = dialog.cancel().await;
                        }
                    }
                    // once the race has an outcome its deadline is past: waiting on it again would spin
                    _ = tokio::time::sleep_until(deadline), if race.outcome().is_none() => {
                        if race.poll(Instant::now()) == race::Action::Cancel {
                            let _ = dialog.cancel().await;
                        }
                    }
                }
            };
            let unreachable = race.outcome().is_none()
                && !*lock(&ringing)
                && match &result {
                    Ok(Ok((_, None))) | Ok(Err(_)) => true,
                    Ok(Ok((_, Some(resp)))) => u16::from(resp.status_code.clone()) == 503,
                    Err(_) => false,
                };
            if unreachable && !rest.as_slice().is_empty() {
                watcher.abort();
                let why = match &result {
                    Ok(Ok((_, Some(resp)))) => format!("answered {}", resp.status_code),
                    Ok(Err(err)) => err.to_string(),
                    _ => "no answer".to_string(),
                };
                tracing::warn!("SIP leg {} to trunk {}: {}: {why}", request.leg, trunk.id, target.addr);
                if let Ok((_, next)) = self.connect_next(trunk, &mut rest).await {
                    target = next;
                    authorization = None;
                    attempts = 0;
                    continue;
                }
            }
            let (_, response) = match result {
                Ok(Ok(done)) => done,
                Ok(Err(err)) => {
                    watcher.abort();
                    return Err(sip_err(err));
                }
                Err(err) => {
                    watcher.abort();
                    return Err(err.to_string());
                }
            };
            let Some(resp) = response else {
                watcher.abort();
                return Ok(Some(gave_up_reason(&race)));
            };
            let code = u16::from(resp.status_code.clone());
            match code {
                200..=299 => {
                    let tag = resp
                        .to_header()
                        .ok()
                        .and_then(|h| h.tag().ok().flatten())
                        .map(|t| t.value().to_string())
                        .unwrap_or_default();
                    if race.answered(&tag) != race::Action::Confirm {
                        // the 2xx crossed our CANCEL: rsipstack ACKs and ends it with BYE
                        watcher.abort();
                        return Ok(Some(gave_up_reason(&race)));
                    }
                    let answer = String::from_utf8_lossy(&resp.body).into_owned();
                    if let Some(entry) = lock(&self.legs).get_mut(&request.leg) {
                        entry.answered = true;
                        entry.give_up = None;
                    }
                    self.emit(UaEvent::Answered {
                        leg: request.leg.clone(),
                        answer,
                    });
                    // the watcher carries on, for the dialog's end and its re-INVITEs
                    return Ok(None);
                }
                401 | 407 if authorization.is_none() && race.outcome().is_none() => {
                    watcher.abort();
                    let value = answer_challenge(&resp, &trunk.credentials, "INVITE", &callee.to_string())?;
                    authorization = Some(if code == 407 {
                        Header::ProxyAuthorization(value.into())
                    } else {
                        Header::Authorization(value.into())
                    });
                }
                487 if race.outcome().is_some() => {
                    watcher.abort();
                    return Ok(Some(gave_up_reason(&race)));
                }
                _ => {
                    watcher.abort();
                    race.failed(code);
                    return Ok(Some(match code {
                        486 => EndReason::Busy,
                        600 | 603 => EndReason::Declined,
                        _ => EndReason::Failed(Some(code)),
                    }));
                }
            }
        }
        Ok(Some(EndReason::Failed(Some(407))))
    }

    /// Follows an outbound dialog's states: ringing, then once confirmed its re-INVITEs and its end.
    fn watch_early(
        self: &Arc<Self>,
        leg: String,
        states: DialogStateReceiver,
        ringing: Arc<Mutex<bool>>,
    ) -> tokio::task::JoinHandle<()> {
        let inner = Arc::clone(self);
        tokio::spawn(async move { inner.watch(leg, states, Some(ringing)).await })
    }

    async fn watch(self: Arc<Self>, leg: String, mut states: DialogStateReceiver, ringing: Option<Arc<Mutex<bool>>>) {
        while let Some(state) = states.recv().await {
            match state {
                DialogState::Early(_, resp) => {
                    if let Some(ringing) = &ringing {
                        let first = !std::mem::replace(&mut *lock(ringing), true);
                        if first && u16::from(resp.status_code.clone()) >= 180 {
                            self.emit(UaEvent::Ringing { leg: leg.clone() });
                        }
                    }
                }
                DialogState::Updated(_, req, handle) => {
                    if req.method == Method::Invite && !req.body.is_empty() {
                        let (reply, answer) = oneshot::channel();
                        self.emit(UaEvent::Reoffer {
                            leg: leg.clone(),
                            offer: String::from_utf8_lossy(&req.body).into_owned(),
                            reply,
                        });
                        match tokio::time::timeout(DECIDE_WAIT, answer).await {
                            Ok(Ok(Some(sdp))) => {
                                let _ = handle
                                    .respond(
                                        StatusCode::OK,
                                        Some(vec![Header::ContentType("application/sdp".into())]),
                                        Some(sdp.into_bytes()),
                                    )
                                    .await;
                            }
                            _ => {
                                let _ = handle.reply(StatusCode::NotAcceptableHere).await;
                            }
                        }
                    } else {
                        let _ = handle.reply(StatusCode::OK).await;
                    }
                }
                DialogState::Info(_, _, handle) | DialogState::Options(_, _, handle) => {
                    let _ = handle.reply(StatusCode::OK).await;
                }
                // a desk phone's blind transfer (RFC 3515): checked by the host first; one it took is accepted and the
                // phone told it went (its NOTIFY, so it hangs up), one it refused is answered 403 so the phone keeps the
                // call; an attended one (Replaces, RFC 3891) is not taken
                DialogState::Refer(id, req, handle) => {
                    let target = header_values(&req.headers, "Refer-To")
                        .into_iter()
                        .chain(header_values(&req.headers, "r"))
                        .next()
                        .and_then(|value| refer_target(&value));
                    match target {
                        Some(target) => {
                            let (reply, decision) = oneshot::channel();
                            self.emit(UaEvent::Refer {
                                leg: leg.clone(),
                                target,
                                reply,
                            });
                            let taken = matches!(tokio::time::timeout(DECIDE_WAIT, decision).await, Ok(Ok(true)));
                            if !taken {
                                let _ = handle.reply(StatusCode::Forbidden).await;
                                continue;
                            }
                            let _ = handle.reply(StatusCode::Accepted).await;
                            if let Some(Dialog::Invite(dialog)) = self.dialogs.get_dialog(&id) {
                                tokio::spawn(async move {
                                    let _ = dialog
                                        .notify_refer(StatusCode::OK, "terminated;reason=noresource")
                                        .await;
                                });
                            }
                        }
                        None => {
                            let _ = handle.reply(StatusCode::NotImplemented).await;
                        }
                    }
                }
                DialogState::Notify(_, _, handle)
                | DialogState::Message(_, _, handle)
                | DialogState::Publish(_, _, handle) => {
                    let _ = handle.reply(StatusCode::NotImplemented).await;
                }
                DialogState::Terminated(id, why) => {
                    self.dialogs.remove_dialog(&id);
                    {
                        let mut legs = lock(&self.legs);
                        // an outbound leg not yet answered reports its own outcome; a leg already gone was hung up here
                        match legs.get(&leg) {
                            None => break,
                            Some(entry) if matches!(entry.kind, LegKind::Outbound) && !entry.answered => break,
                            Some(_) => {
                                legs.remove(&leg);
                            }
                        }
                    }
                    let reason = match why {
                        TerminatedReason::UacBye | TerminatedReason::UasBye => EndReason::Bye,
                        TerminatedReason::UacCancel => EndReason::Canceled,
                        TerminatedReason::Timeout => EndReason::Failed(Some(408)),
                        TerminatedReason::UacBusy | TerminatedReason::UasBusy => EndReason::Busy,
                        TerminatedReason::UasDecline => EndReason::Declined,
                        TerminatedReason::UacOther(code) | TerminatedReason::UasOther(code) => {
                            EndReason::Failed(Some(u16::from(code)))
                        }
                        TerminatedReason::ProxyError(code) => EndReason::Failed(Some(u16::from(code))),
                        TerminatedReason::ProxyAuthRequired => EndReason::Failed(Some(407)),
                    };
                    self.emit(UaEvent::Ended {
                        leg: leg.clone(),
                        reason,
                    });
                    break;
                }
                _ => {}
            }
        }
    }

    // ---------- inbound ----------

    async fn incoming(self: Arc<Self>, mut tx: Transaction) {
        let method = tx.original.method.clone();
        if let Some(Dialog::Invite(mut dialog)) = self.dialogs.match_dialog(&tx) {
            if let Err(err) = dialog.handle(&mut tx).await {
                tracing::debug!("SIP {method} in a dialog: {err}");
            }
            return;
        }
        let source = source_of(&tx);
        let trunk = source.and_then(|s| self.trunk_by_address(s.ip(), &user_of(&tx.original.uri)));
        match method {
            Method::Invite | Method::Register => {}
            Method::Options if trunk.is_some() => {
                let _ = tx.reply(StatusCode::OK).await;
                return;
            }
            Method::Ack => return,
            _ if trunk.is_some() => {
                let _ = tx.reply(StatusCode::CallTransactionDoesNotExist).await;
                return;
            }
            // anything else from a stranger is not answered
            _ => return,
        }
        if method == Method::Register {
            if self.phones.is_some() {
                // the registrar (V4): a phone's REGISTER, from wherever it is
                self.register_phone(tx, source).await;
            } else {
                // a trunk does not register here, and with the registrar off no one can: refused without a
                // challenge, so a phone pointed here does not count failures against its source until it is blocked
                let _ = tx.reply(StatusCode::Forbidden).await;
            }
            return;
        }
        let caller = match trunk {
            Some(trunk) => Caller::Trunk(trunk),
            None => match self.authenticate(&mut tx, source, true).await {
                Some(caller) => caller,
                None => return,
            },
        };
        self.new_call(tx, caller, source).await;
    }

    /// The trunk a request from `ip` to `called` (its Request-URI's user) came on. Several trunks may be at one address
    /// (a carrier's): it is the called number's own ([`TrunkConfig::carries`]), else an administrator's, the first by id.
    fn trunk_by_address(&self, ip: IpAddr, called: &str) -> Option<TrunkConfig> {
        lock(&self.trunks)
            .values()
            .filter(|t| t.is_at(ip) && (t.config.own_number.is_none() || t.config.carries(called)))
            .min_by_key(|t| (t.config.own_number.is_none(), t.config.id.clone()))
            .map(|t| t.config.clone())
    }

    /// Whether `ip` is an address of a trunk an administrator set up: one never blocked, and known before it
    /// authenticates. A number's own trunk is at a host its person named, so its address gets neither.
    fn trunk_address(&self, ip: IpAddr) -> bool {
        lock(&self.trunks)
            .values()
            .any(|t| t.config.own_number.is_none() && t.is_at(ip))
    }

    /// A request from an address that is not a trunk's: its digest answer must name a PBX trunk's username (`trunks`),
    /// or, with the registrar on, a phone's (its verifiers). A missing or stale answer, or one with a nonce not issued
    /// to its source, is challenged; a failed one counts against the source, unless the source is a trunk's address
    /// (SEC-COM-25). An answer for another Request-URI is refused (SEC-COM-28).
    async fn authenticate(&self, tx: &mut Transaction, source: Option<SocketAddr>, trunks: bool) -> Option<Caller> {
        let proxy = tx.original.method == Method::Invite;
        let header_name = if proxy { "Proxy-Authorization" } else { "Authorization" };
        let given = header_values(&tx.original.headers, header_name)
            .into_iter()
            .find_map(|v| Authorization::parse(&v))
            .filter(|auth| !self.refuse_md5 || auth.algorithm != Some(Algorithm::Md5));
        let method = tx.original.method.to_string();
        let ip = source.map(|source| source.ip());
        // the answer's response covers its own uri: one for another Request-URI may be a valid answer moved onto this
        // request (RFC 7616 §3.4.6). Not counted, since a client that writes the URI another way is no attacker.
        if given
            .as_ref()
            .is_some_and(|auth| !uri_matches(&auth.uri, &tx.original.uri))
        {
            tracing::debug!(
                "SIP {method}: the digest uri is not the Request-URI {}",
                tx.original.uri
            );
            let _ = tx.reply(StatusCode::Forbidden).await;
            return None;
        }
        // a device domain of its own (set_device_realms): its nonces and its directory's realm
        let realm = self.realm_of(tx, given.as_ref());
        let verdict = match given.as_ref() {
            None => None,
            Some(auth) => {
                // a PBX trunk's credentials only: a provider's are its account's, never a way in
                let trunk = lock(&self.trunks)
                    .values()
                    .find(|t| {
                        let c = &t.config.credentials;
                        trunks
                            && t.config.inbound_digest
                            && c.auth_username
                                .as_deref()
                                .filter(|u| !u.is_empty())
                                .unwrap_or(&c.username)
                                == auth.username
                            && !c.password.is_empty()
                    })
                    .map(|t| t.config.clone());
                match trunk {
                    Some(trunk) => {
                        let password = trunk.credentials.password.clone();
                        let verdict = lock(&self.nonces).verify(auth, &method, Some(&password), now_secs(), ip);
                        Some((verdict, Some(Caller::Trunk(trunk))))
                    }
                    None if self.phones.is_some() => {
                        let (verdict, device) = self.check_device(auth, &method, realm.as_deref(), ip).await;
                        Some((verdict, device.map(|device| Caller::Device(device, realm.clone()))))
                    }
                    None => Some((lock(&self.nonces).verify(auth, &method, None, now_secs(), ip), None)),
                }
            }
        };
        match verdict {
            Some((Verdict::Valid, Some(caller))) => {
                if let Some(source) = source {
                    lock(&self.guard).success(source.ip());
                    // a stream connection it came over has authenticated: it is kept past the deadline (SEC-COM-26)
                    if phones::transport_in(tx) != Transport::Udp {
                        lock(&self.authenticated).insert(source);
                    }
                }
                Some(caller)
            }
            // no answer, a stale one, or one to a challenge this source was not sent (its source may be forged): a
            // challenge to the source, and no failed attempt
            None | Some((Verdict::Stale | Verdict::Foreign, _)) => {
                let stale = matches!(verdict, Some((Verdict::Stale, _)));
                let algorithms: &[Algorithm] = if self.refuse_md5 {
                    &[Algorithm::Sha256]
                } else {
                    &[Algorithm::Sha256, Algorithm::Md5]
                };
                let challenges = match realm.as_deref() {
                    Some(realm) => lock(&self.device_realms)
                        .get(realm)
                        .map(|book| book.challenges(now_secs(), algorithms, stale, ip))
                        .unwrap_or_default(),
                    None => lock(&self.nonces).challenges(now_secs(), algorithms, stale, ip),
                };
                let headers = challenges
                    .into_iter()
                    .map(|c| {
                        if proxy {
                            Header::ProxyAuthenticate(c.into())
                        } else {
                            Header::WwwAuthenticate(c.into())
                        }
                    })
                    .collect();
                let code = if proxy {
                    StatusCode::ProxyAuthenticationRequired
                } else {
                    StatusCode::Unauthorized
                };
                let _ = tx.reply_with(code, headers, None).await;
                None
            }
            // whoever holds the verifiers could not be asked (an edge node's local node away): no failed attempt
            Some((Verdict::Unavailable, _)) => {
                let _ = tx.reply(StatusCode::ServiceUnavailable).await;
                None
            }
            Some(_) => {
                let username = given.map(|a| a.username).unwrap_or_default();
                // a trunk's address is never blocked: its calls are taken by address, and a block would drop them
                let blocked = match source.filter(|source| !self.trunk_address(source.ip())) {
                    Some(source) => {
                        let failure = lock(&self.guard).failure(source.ip(), Instant::now());
                        self.emit(UaEvent::AuthFailure {
                            source: source.ip(),
                            username,
                            blocked: failure == Failure::Blocked,
                        });
                        matches!(failure, Failure::Blocked | Failure::StillBlocked)
                    }
                    None => false,
                };
                if !blocked {
                    let _ = tx.reply(StatusCode::Forbidden).await;
                }
                None
            }
        }
    }

    async fn new_call(self: Arc<Self>, mut tx: Transaction, caller: Caller, source: Option<SocketAddr>) {
        let request = tx.original.clone();
        // a dialog over UDP is routed by the peer's Contact: one that names another transport would have this side
        // dial a new stream connection where it says (SEC-COM-84), so such a call is not taken
        if phones::transport_in(&tx) == Transport::Udp && contact_transport_differs(&request) {
            tracing::info!("SIP INVITE from {source:?}: its Contact names a stream transport over UDP; refused");
            let _ = tx.reply(StatusCode::BadRequest).await;
            return;
        }
        // a trunk's call, or a registered phone's over the transport it came by; a number's own trunk brings that
        // number's calls alone
        let (trunk_id, own_number, device, transport) = match caller {
            Caller::Trunk(trunk) => (trunk.id, trunk.own_number, None, trunk.transport),
            Caller::Device(device, _) => (String::new(), None, Some(device.id), phones::transport_in(&tx)),
        };
        let to = own_number.unwrap_or_else(|| user_of(&request.uri));
        let (from, from_name) = match request.from_header().ok().and_then(|h| h.typed().ok()) {
            Some(from) => (user_of(&from.uri), from.display_name.clone()),
            None => (String::new(), None),
        };
        let call_id = request
            .call_id_header()
            .map(|h| h.value().to_string())
            .unwrap_or_default();
        if request.body.is_empty() {
            // an INVITE without an offer (late offer) is not supported
            let _ = tx.reply(StatusCode::NotAcceptableHere).await;
            return;
        }
        let offer = String::from_utf8_lossy(&request.body).into_owned();
        let contact = Uri::try_from(self.contact(transport, &to).as_str()).ok();
        let (states_tx, states) = self.dialogs.new_dialog_state_channel();
        let dialog = match self.dialogs.get_or_create_server_invite(&tx, states_tx, None, contact) {
            Ok(dialog) => dialog,
            Err(err) => {
                tracing::debug!("SIP INVITE {call_id}: {err}");
                let _ = tx.reply(StatusCode::ServerInternalError).await;
                return;
            }
        };
        // the transaction's own handling: 100 Trying, the CANCEL, the ACK
        {
            let mut handler = dialog.clone();
            tokio::spawn(async move {
                let _ = handler.handle(&mut tx).await;
            });
        }
        let (reply, decision) = oneshot::channel();
        self.emit(UaEvent::Incoming(IncomingCall {
            trunk_id,
            to,
            from,
            from_name,
            call_id: call_id.clone(),
            offer,
            source: source.unwrap_or_else(|| SocketAddr::from(([0, 0, 0, 0], 0))),
            device,
            reply,
        }));
        match tokio::time::timeout(DECIDE_WAIT, decision).await {
            Ok(Ok(Decision::Ring { leg, answer })) => {
                lock(&self.legs).insert(
                    leg.clone(),
                    Leg {
                        kind: LegKind::Inbound,
                        dialog: Some(dialog.clone()),
                        give_up: None,
                        answer: Some(answer),
                        answered: false,
                    },
                );
                if let Err(err) = dialog.ringing(None, None) {
                    tracing::debug!("SIP INVITE {call_id}: 180 not sent: {err}");
                }
                let early = lock(&self.early)
                    .remove(&leg)
                    .is_some_and(|at| at.elapsed() < EARLY_TTL);
                if early {
                    if let Err(err) = self.accept(&leg) {
                        tracing::debug!("SIP leg {leg}: not answered: {err}");
                    }
                }
                let inner = Arc::clone(&self);
                tokio::spawn(async move { inner.watch(leg, states, None).await });
            }
            Ok(Ok(Decision::Reject(code))) => {
                let _ = dialog.reject(Some(status_code(code)), None);
            }
            _ => {
                let _ = dialog.reject(Some(StatusCode::TemporarilyUnavailable), None);
            }
        }
    }
}

/// A display name for a From header: no control characters, quotes or backslashes, at most 60 characters.
fn display_name(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .take(60)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Whether an extra header can go into a request as it is: a token name, and a value with no control characters.
fn header_safe(name: &str, value: &str) -> bool {
    let ok = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-.!%*_+`'~".contains(c))
        && !value.chars().any(char::is_control);
    if !ok {
        tracing::warn!("SIP: the header {name:?} is not sent, it is not a plain header");
    }
    ok
}

/// Why a request to one of a trunk's targets failed.
enum Miss {
    /// No connection, no answer in time, or a 503: the next target is tried (RFC 3263 §4.3).
    Unreachable(String),
    /// The trunk's own answer, which another of its targets would give too.
    Refused(String),
}

impl From<String> for Miss {
    fn from(err: String) -> Miss {
        Miss::Refused(err)
    }
}

fn gave_up_reason(race: &Race) -> EndReason {
    match race.outcome() {
        Some(race::Outcome::TimedOut) => EndReason::TimedOut,
        Some(race::Outcome::Failed(code)) => EndReason::Failed(Some(code)),
        _ => EndReason::Canceled,
    }
}

/// Where a request came from: its top Via with `received` and `rport` (RFC 3581), which the transport fills in.
fn source_of(tx: &Transaction) -> Option<SocketAddr> {
    if let Some(remote) = tx.connection.as_ref().and_then(|c| c.get_remote_addr()) {
        if let Ok(addr) = remote.get_socketaddr() {
            return Some(addr);
        }
    }
    let via = tx.original.via_header().ok()?;
    let (_, host_with_port) = SipConnection::parse_target_from_via(via).ok()?;
    SocketAddr::try_from(host_with_port).ok()
}

/// The expiry a 200 to a REGISTER granted (its Contact's `expires`, else its Expires header).
fn granted_expires(resp: &Response) -> Option<u32> {
    for contact in header_values(&resp.headers, "Contact") {
        if let Some(value) = contact.split(';').find_map(|p| p.trim().strip_prefix("expires=")) {
            if let Ok(n) = value.trim().parse() {
                return Some(n);
            }
        }
    }
    header_values(&resp.headers, "Expires")
        .first()
        .and_then(|v| v.trim().parse().ok())
}

/// The Authorization value for a 401 or 407, checked against the trunk's realm and algorithms.
fn answer_challenge(resp: &Response, credentials: &Credentials, method: &str, uri: &str) -> Result<String, String> {
    let name = if u16::from(resp.status_code.clone()) == 407 {
        "Proxy-Authenticate"
    } else {
        "WWW-Authenticate"
    };
    let challenges: Vec<Challenge> = header_values(&resp.headers, name)
        .iter()
        .filter_map(|v| Challenge::parse(v))
        .collect();
    let challenge = digest::choose(&challenges, credentials).map_err(|r| r.to_string())?;
    digest::answer(credentials, challenge, method, uri, &digest::cnonce()).map_err(|r| r.to_string())
}

#[cfg(test)]
#[path = "ua_tests.rs"]
mod tests;
