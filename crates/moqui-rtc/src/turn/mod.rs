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

//! The embedded TURN server (plans/archive/Comms-Framework.md §6.5, W4, D-W4), on `turn-server-proto`, sans-IO like the SFU:
//! the caller owns the listeners (UDP, TCP, TLS) and the relay sockets, and hands in what arrives.
//!
//! - **Credentials** are the TURN REST form coturn's `use-auth-secret` takes: the username is `<expiry>:<legId>` (the
//!   expiry in Unix seconds) and the password is base64 of HMAC-SHA1 of the username with `media-server/turn-server@auth-secret`
//!   ([`password`]). The call services make them only for an admitted leg (`get#IceServers`). A username is taken the
//!   first time it is seen while it has not expired and its leg is not revoked; an expired or revoked one is refused,
//!   refreshes and new allocations included.
//! - **Relay peers** are only the media nodes' media ports ([`TurnConfig::allowed_peers`], address and port): a
//!   permission to any other address, or a channel to any other address and port, is refused before the server sees
//!   it, and nothing is relayed to or from one (another port on a media node's address included). Standard TURN credentials do
//!   not bind a relay to one call; this rule does. The one exception is an XMPP user's own credential (leg
//!   `xmpp.<userId>`, `XmppServices.get#IceServers`, XEP-0215), for calls between XMPP clients: it may relay to public
//!   unicast addresses too, never to loopback, private, link-local, shared or documentation ranges ([`is_public`]), nor
//!   another port of a media node's address or of the listeners' own, so it cannot reach into the server's own networks
//!   or the server itself.
//! - **Pairings** (plans/archive/Edge-Node2.md §4.1, E16): on an edge node a local node's legs are signed with a secret of
//!   its pairing alone ([`pairing_secret`], derived from `media-server/turn-server@auth-secret`, the pairing's id and what changes each
//!   time it pairs), which its link hands it, and their usernames name the pairing (`<expiry>:<legId>@<pairing>`,
//!   [`PAIRING_SEPARATOR`]; only with [`TurnConfig::pairings`], on a node that takes links). Only a pairing in
//!   [`Turn::set_pairings`] is taken, with its secret then: revoking one, or pairing it again, refuses its usernames
//!   from then on and closes its
//!   relays, with no new `media-server/turn-server@auth-secret`. A leg of a pairing is never an XMPP user's own.
//! - **Quotas:** allocations per leg (whatever username of it asks) and in all, and a bandwidth per allocation, past
//!   which data is dropped. A request that names its user by a hash (USERHASH) or by two names is dropped: whose it
//!   is cannot be told as the server tells it. The servers are given a username only for a request whose
//!   MESSAGE-INTEGRITY holds for it, and an ALLOCATE is remembered only from such a request, until the server allocates
//!   for it or answers it otherwise. A username signs in from a limited number of addresses ([`MAX_ADDRESSES`]).
//! - **Revocation** ([`Turn::revoke_leg`]): the leg's username is refused from then on, its allocations' relay sockets
//!   close, and nothing more is relayed for them.
//!
//! TCP and TLS clients are handed in a message at a time ([`frame_len`] splits the stream: a STUN message or a
//! ChannelData, padded to four bytes on a stream).

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use turn_server_proto::api::{
    SocketAllocateError, TcpConnectError, Transmit as TurnTransmit, TurnServerApi, TurnServerPollRet,
};
use turn_server_proto::server::TurnServer;
use turn_server_proto::types::attribute::XorPeerAddress;
use turn_server_proto::types::message::{ALLOCATE, CHANNEL_BIND, CREATE_PERMISSION, REFRESH};
use turn_server_proto::types::stun::attribute::{Userhash, Username};
use turn_server_proto::types::stun::message::{
    LongTermKeyCredentials, Message, MessageClass, MessageIntegrityCredentials,
};
use turn_server_proto::types::stun::prelude::{Attribute, AttributeFromRaw, AttributeStaticType};
use turn_server_proto::types::{AddressFamily, TransportType};

use crate::sfu::Proto;

/// How long a revoked leg stays refused (past any credential made for it).
const REVOKED_FOR: Duration = Duration::from_secs(24 * 3600);
/// The longest wait [`Turn::next_timeout`] gives, so revocations and expiries are looked at.
const MAX_WAIT: Duration = Duration::from_secs(1);

/// The leg prefix of an XMPP user's own credential, which may relay to public addresses.
pub const XMPP_LEG: &str = "xmpp.";

/// Between a leg and the pairing it belongs to in a TURN username: `<expiry>:<legId>@<pairing>`.
pub const PAIRING_SEPARATOR: char = '@';

/// The most client addresses one username signs in from, each kept until its allocation ends or the username expires. A
/// browser takes one for each of its interfaces and each server URL, again with each restart of ICE.
const MAX_ADDRESSES: usize = 256;

/// The longest leg part of a username (after the expiry): a leg id, and its pairing's id when it has one.
const MAX_LEG: usize = 192;

/// A public unicast address: not unspecified, loopback, private, shared (100.64/10), link-local, multicast, broadcast,
/// documentation, benchmarking or unique-local; an IPv4-mapped IPv6 address and a 6to4 one (2002::/16) as the IPv4
/// address they carry; for IPv6 otherwise only global unicast `2000::/3`, with no Teredo, benchmarking or documentation
/// address, and no IPv4-compatible (::/96) or NAT64 (64:ff9b::/96 and /48) address, which carry an IPv4 address that
/// may be inside.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            !(v4.is_unspecified()
                || v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_documentation()
                || a == 0
                || a >= 240
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (b == 18 || b == 19))
                || (a == 192 && b == 0 && c == 0))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public(IpAddr::V4(v4));
            }
            let segments = v6.segments();
            let first = segments[0];
            if first == 0x2002 {
                let [a, b] = segments[1].to_be_bytes();
                let [c, d] = segments[2].to_be_bytes();
                return is_public(IpAddr::V4(std::net::Ipv4Addr::new(a, b, c, d)));
            }
            // global unicast 2000::/3 only (so no loopback, unique local, link-local, site-local fec0::/10,
            // multicast, IPv4-compatible, IPv4-translated ::ffff:0:0:0/96 or NAT64), less the IETF protocol range
            // 2001::/23 (Teredo, benchmarking, ORCHID) and documentation 2001:db8::/32 and 3fff::/20: the ranges
            // moqui_lib::net::internal_address refuses, which also takes NAT64 by the address inside
            (first & 0xe000) == 0x2000
                && !(first == 0x2001 && segments[1] < 0x0200)
                && !(first == 0x2001 && segments[1] == 0x0db8)
                && (first & 0xfff0) != 0x3ff0
        }
    }
}

/// The password of a TURN REST username: base64 of HMAC-SHA1 of the username with the shared secret.
pub fn password(secret: &[u8], username: &str) -> String {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("HMAC takes a key of any length");
    mac.update(username.as_bytes());
    STANDARD.encode(mac.finalize().into_bytes())
}

/// The secret the credentials of the pairing `pairing` are signed with: base64 of HMAC-SHA1 of the pairing's id (behind
/// a prefix no username has) with the shared secret. The edge node hands it to that pairing's local node only.
pub fn pairing_secret(secret: &[u8], pairing: &str, salt: &str) -> String {
    password(secret, &format!("moqui-turn-pairing\u{0}{pairing}\u{0}{salt}"))
}

/// The pairing a username's leg part names (`<legId>@<pairing>`), `None` for the server's own legs.
pub fn pairing_of(leg: &str) -> Option<&str> {
    leg.rsplit_once(PAIRING_SEPARATOR)
        .map(|(_, pairing)| pairing)
        .filter(|pairing| !pairing.is_empty())
}

/// A credential for a leg, good until `expiry` (Unix seconds): (username, password).
pub fn credential(secret: &[u8], leg: &str, expiry: u64) -> (String, String) {
    let username = format!("{expiry}:{leg}");
    let pass = password(secret, &username);
    (username, pass)
}

/// The length of the first message of a TURN stream (TCP or TLS): a STUN message or a ChannelData padded to four
/// bytes; None until its header has arrived.
pub fn frame_len(buf: &[u8]) -> Option<usize> {
    if buf.len() < 4 {
        return None;
    }
    let length = usize::from(u16::from_be_bytes([buf[2], buf[3]]));
    match buf[0] >> 6 {
        0 => Some(20 + length),
        1 => Some(4 + length.div_ceil(4) * 4),
        _ => Some(buf.len()),
    }
}

#[derive(Debug, Clone)]
pub struct TurnConfig {
    pub realm: String,
    pub secret: Vec<u8>,
    /// The only addresses and ports relayed to and from: the media nodes' media ports. A permission (by address
    /// alone, RFC 8656) is taken for any of their addresses; a channel and the data need the port too.
    pub allowed_peers: Vec<SocketAddr>,
    pub max_allocations: usize,
    /// Allocations of one leg at once, over all of its usernames.
    pub max_per_user: usize,
    /// A node that takes links: a username may name a pairing (`<leg>@<pairing>`), checked with that pairing's
    /// secret. Off, every username is the server's own, `@` and all.
    pub pairings: bool,
    /// Each allocation's relayed data, each way, in kilobits a second.
    pub max_kbps: u64,
    /// This host's own addresses (its interfaces', its public and its services' public ones): never a peer of an XMPP
    /// user's credential, whatever the listeners are bound to, nor any address in the /64 of an IPv6 one, whose other
    /// addresses the host may also hold (privacy addresses, a prefix routed to it) (SEC-COM-18). The host reads its
    /// interfaces again now and then ([`Turn::set_own_addresses`]).
    pub own_addresses: Vec<std::net::IpAddr>,
}

impl Default for TurnConfig {
    fn default() -> Self {
        TurnConfig {
            realm: "moqui".to_string(),
            secret: Vec::new(),
            allowed_peers: Vec::new(),
            max_allocations: 1_000,
            max_per_user: 2,
            max_kbps: 4_000,
            pairings: false,
            own_addresses: Vec::new(),
        }
    }
}

/// Whether `ip` is the host address `own`: the same IPv4 address, or an IPv6 address in `own`'s /64.
fn same_host(own: IpAddr, ip: IpAddr) -> bool {
    match (own, ip) {
        (IpAddr::V6(own), IpAddr::V6(ip)) => own.octets()[..8] == ip.octets()[..8],
        (own, ip) => own == ip,
    }
}

/// What the caller does next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnOutput {
    /// Send from `from` (a listener or a relay socket) to `to`.
    Transmit {
        proto: Proto,
        from: SocketAddr,
        to: SocketAddr,
        data: Vec<u8>,
    },
    /// Bind a UDP relay socket for the client at `client` of the listener `listen` and call
    /// [`Turn::relay_allocated`] with its address.
    AllocateRelay {
        listen: SocketAddr,
        proto: Proto,
        client: SocketAddr,
        family: AddressFamily,
    },
    /// Close the relay socket bound at `relayed`.
    CloseRelay { relayed: SocketAddr },
    /// Close the stream from `remote` on the listener `local`.
    CloseStream { local: SocketAddr, remote: SocketAddr },
}

/// A bucket of bytes for one allocation's data.
#[derive(Debug, Clone)]
struct Bucket {
    tokens: f64,
    at: Instant,
}

#[derive(Debug, Clone)]
struct Allocation {
    username: String,
    leg: Arc<str>,
    relayed: Option<SocketAddr>,
    bucket: Bucket,
}

pub struct Turn {
    config: TurnConfig,
    /// The time the server's own clock counts from.
    epoch: Instant,
    servers: Vec<TurnServer>,
    users: HashSet<String>,
    revoked: HashMap<Arc<str>, Instant>,
    /// The pairings whose legs are taken ([`Turn::set_pairings`]), each with what its secret is derived from besides
    /// its id.
    pairings: HashMap<String, String>,
    /// The usernames of pairings given to the servers, with the pairing's salt they were given under.
    user_salts: HashMap<String, String>,
    /// By (listener, client).
    allocations: HashMap<(SocketAddr, SocketAddr), Allocation>,
    /// Requests for an allocation that the server is about to allocate for, by (listener, client), with their
    /// username: only a request whose MESSAGE-INTEGRITY holds, and one the server answered instead is forgotten.
    asked: HashMap<(SocketAddr, SocketAddr), String>,
    /// The addresses each username signed in from, by (listener, client): the server keeps each one that has no
    /// allocation for as long as it runs, so a username has at most [`MAX_ADDRESSES`].
    signed_in: HashMap<String, HashSet<(SocketAddr, SocketAddr)>>,
    relays: HashMap<SocketAddr, (SocketAddr, SocketAddr)>,
    out: VecDeque<TurnOutput>,
    next: Option<Instant>,
}

impl std::fmt::Debug for Turn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Turn")
            .field("allocations", &self.allocations.len())
            .finish()
    }
}

fn proto_of(t: TransportType) -> Proto {
    match t {
        TransportType::Udp => Proto::Udp,
        _ => Proto::Tcp,
    }
}

fn transport_of(p: Proto) -> TransportType {
    match p {
        Proto::Udp => TransportType::Udp,
        Proto::Tcp => TransportType::Tcp,
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// The leg of a username that is still good (not expired), with its pairing when it names one; None for one that is
/// not ours.
fn leg_of(username: &str, now_unix: u64) -> Option<&str> {
    let (expiry, leg) = username.split_once(':')?;
    let expiry: u64 = expiry.parse().ok()?;
    (expiry > now_unix && !leg.is_empty() && leg.len() <= MAX_LEG).then_some(leg)
}

impl Turn {
    /// A TURN server on these listeners (a transport and the address clients reach).
    pub fn new(config: TurnConfig, listeners: &[(Proto, SocketAddr)]) -> Self {
        let servers = listeners
            .iter()
            .map(|(proto, addr)| {
                let mut server = TurnServer::new(transport_of(*proto), *addr, config.realm.clone());
                server.set_nonce_expiry_duration(Duration::from_secs(600));
                server
            })
            .collect();
        Turn {
            config,
            epoch: Instant::now(),
            servers,
            users: HashSet::new(),
            revoked: HashMap::new(),
            pairings: HashMap::new(),
            user_salts: HashMap::new(),
            allocations: HashMap::new(),
            asked: HashMap::new(),
            signed_in: HashMap::new(),
            relays: HashMap::new(),
            out: VecDeque::new(),
            next: None,
        }
    }

    /// The server's clock for `now`: the time since the epoch.
    fn clock(&self, now: Instant) -> turn_server_proto::types::Instant {
        let nanos = i64::try_from(now.saturating_duration_since(self.epoch).as_nanos()).unwrap_or(i64::MAX);
        turn_server_proto::types::Instant::from_nanos(nanos)
    }

    pub fn allocation_count(&self) -> usize {
        self.allocations.len()
    }

    fn server_at(&mut self, listen: SocketAddr, transport: TransportType) -> Option<&mut TurnServer> {
        self.servers
            .iter_mut()
            .find(|s| s.listen_address() == listen && s.transport() == transport)
    }

    /// A peer `addr` may be relayed to: a media node's media port, or for an XMPP user's own credential a public
    /// address. With `any_port` (a permission, which RFC 8656 keys by address alone) only the address is matched.
    /// The XMPP rule never reaches a media node's other ports, nor this server's own addresses (its listeners' ports
    /// or any other): a relay there would come from inside, past a firewall that keeps the outside off them.
    fn peer_allowed(&self, addr: SocketAddr, any_port: bool, leg: Option<&str>) -> bool {
        let ip = addr.ip().to_canonical();
        let mut media_node = false;
        for p in &self.config.allowed_peers {
            if p.ip().to_canonical() == ip {
                if any_port || p.port() == addr.port() {
                    return true;
                }
                media_node = true;
            }
        }
        leg.is_some_and(|leg| leg.starts_with(XMPP_LEG) && self.pairing(leg).is_none())
            && is_public(ip)
            && !media_node
            && !self
                .servers
                .iter()
                .any(|s| s.listen_address().ip().to_canonical() == ip)
            && !self
                .config
                .own_addresses
                .iter()
                .any(|own| same_host(own.to_canonical(), ip))
    }

    /// This host's own addresses from now on ([`TurnConfig::own_addresses`]), as its interfaces are now.
    pub fn set_own_addresses(&mut self, own: Vec<IpAddr>) {
        self.config.own_addresses = own;
    }

    /// The relay peers and the limits from now on, a conf change applied in place (plans/archive/Runtime-Config.md RC8): a new
    /// permission, channel or allocation is held to them, and each allocation's data to the new rate from its next
    /// packet. A permission or channel the server holds already keeps going until it expires (5 and 10 minutes).
    pub fn set_policy(&mut self, allowed_peers: Vec<SocketAddr>, max_allocations: usize, max_kbps: u64) {
        self.config.allowed_peers = allowed_peers;
        self.config.max_allocations = max_allocations;
        self.config.max_kbps = max_kbps;
    }

    /// A listener opened after the start (one that did not open then: plans/archive/Runtime-Config.md RC8), served as those
    /// given to [`Turn::new`] are, with every username taken so far that has not expired. One already served is left as
    /// it is.
    pub fn add_listener(&mut self, proto: Proto, addr: SocketAddr) {
        let transport = transport_of(proto);
        if self
            .servers
            .iter()
            .any(|server| server.listen_address() == addr && server.transport() == transport)
        {
            return;
        }
        let mut server = TurnServer::new(transport, addr, self.config.realm.clone());
        server.set_nonce_expiry_duration(Duration::from_secs(600));
        let now_unix = unix_now();
        for username in &self.users {
            if let Some(leg) = leg_of(username, now_unix) {
                server.add_user(username.clone(), self.password_of(username, leg));
            }
        }
        self.servers.push(server);
    }

    /// A leg refused now: revoked, or of a pairing that is not taken.
    fn is_revoked(&self, leg: &str) -> bool {
        self.revoked.contains_key(leg)
            || self
                .pairing(leg)
                .is_some_and(|pairing| !self.pairings.contains_key(pairing))
    }

    /// The pairing a leg names, on a node that takes links ([`TurnConfig::pairings`]); `None` for the server's own.
    fn pairing<'a>(&self, leg: &'a str) -> Option<&'a str> {
        self.config.pairings.then(|| pairing_of(leg)).flatten()
    }

    /// The password of `username`, whose leg part is `leg`: signed with its pairing's secret, else the shared one.
    fn password_of(&self, username: &str, leg: &str) -> String {
        match self.pairing(leg) {
            Some(pairing) => {
                let salt = self.pairings.get(pairing).map(String::as_str).unwrap_or_default();
                password(pairing_secret(&self.config.secret, pairing, salt).as_bytes(), username)
            }
            None => password(&self.config.secret, username),
        }
    }

    /// The pairings whose legs are taken from now on (an edge node's active ones), each with what its secret is
    /// derived from besides its id: a username of any other is refused, the relays of one no longer here, or paired
    /// again since (another salt), close, and the usernames of one paired again are checked with its new secret, so
    /// a credential of the pairing before fails.
    pub fn set_pairings(&mut self, now: Instant, pairings: HashMap<String, String>) {
        self.pairings = pairings;
        // the usernames given to the servers under a pairing's secret before: for one paired again since, given again
        // with its new secret, and their relays closed
        let renewed: Vec<String> = self
            .user_salts
            .iter()
            .filter(|(username, salt)| {
                let pairing = username.split_once(':').and_then(|(_, leg)| self.pairing(leg));
                pairing.is_some_and(|pairing| self.pairings.get(pairing).is_some_and(|now| now != *salt))
            })
            .map(|(username, _)| username.clone())
            .collect();
        for username in &renewed {
            let Some((_, leg)) = username.split_once(':') else {
                continue;
            };
            let pass = self.password_of(username, leg);
            for server in &mut self.servers {
                server.add_user(username.clone(), pass.clone());
            }
            let salt = self
                .pairing(leg)
                .and_then(|pairing| self.pairings.get(pairing))
                .cloned()
                .unwrap_or_default();
            self.user_salts.insert(username.clone(), salt);
        }
        let gone: Vec<Arc<str>> = self
            .allocations
            .values()
            .filter(|a| {
                renewed.contains(&a.username)
                    || self
                        .pairing(&a.leg)
                        .is_some_and(|pairing| !self.pairings.contains_key(pairing))
            })
            .map(|a| Arc::clone(&a.leg))
            .collect();
        for leg in gone {
            self.close_leg(now, &leg);
        }
    }

    /// A message from a client arrived at the listener `listen`: on UDP a datagram, on a stream one message.
    pub fn handle_client(&mut self, now: Instant, proto: Proto, from: SocketAddr, listen: SocketAddr, data: &[u8]) {
        let transport = transport_of(proto);
        let key = (listen, from);
        // for an ALLOCATE, what `asked` held for its client before it
        let mut asked_before = None;
        if let Ok(message) = Message::from_bytes(data) {
            if message.class() == MessageClass::Request && message.method() == ALLOCATE {
                asked_before = Some(self.asked.get(&key).cloned());
            }
            if !self.admit_message(&message, listen, from) {
                return;
            }
        } else if self.allocations.get(&key).is_some_and(|a| self.is_revoked(&a.leg)) {
            return;
        }
        let tnow = self.clock(now);
        let mark = self.out.len();
        if let Some(server) = self.server_at(listen, transport) {
            let built = server
                .recv(
                    TurnTransmit {
                        data,
                        transport,
                        from,
                        to: listen,
                    },
                    tnow,
                )
                .map(|t| t.build());
            if let Some(t) = built {
                self.send_out(now, proto_of(t.transport), t.from, t.to, t.data);
            }
            self.poll_servers(now);
        }
        // an ALLOCATE the server answered instead of allocating for (an error, a stale nonce) is forgotten, and one
        // from before that still waits for its relay is kept, so `asked` holds only requests about to allocate
        if let Some(before) = asked_before {
            let allocating = self.out.iter().skip(mark).any(
                |out| matches!(out, TurnOutput::AllocateRelay { listen, client, .. } if (*listen, *client) == key),
            );
            if !allocating {
                match before {
                    Some(username) => self.asked.insert(key, username),
                    None => self.asked.remove(&key),
                };
            }
        }
    }

    /// The request's MESSAGE-INTEGRITY holds for `username` with password `pass`.
    fn integrity_holds(&self, message: &Message<'_>, username: &str, pass: &str) -> bool {
        let key: MessageIntegrityCredentials =
            LongTermKeyCredentials::new(username.to_string(), pass.to_string(), self.config.realm.clone()).into();
        message.validate_integrity(&key).is_ok()
    }

    /// Checks a STUN request before the server sees it: its username, the allocation quotas and the relay peers.
    fn admit_message(&mut self, message: &Message<'_>, listen: SocketAddr, from: SocketAddr) -> bool {
        if message.class() != MessageClass::Request {
            return true;
        }
        // the quota and a revocation go by the one name read here. The server would also take RFC 8489's USERHASH of a
        // name it was given, and of two names the last
        let count = |kind| message.iter_attributes().filter(|(_, a)| a.get_type() == kind).count();
        if count(Userhash::TYPE) > 0 || count(Username::TYPE) > 1 {
            tracing::debug!("TURN request refused: a hashed username, or more than one");
            return false;
        }
        let username = message.attribute::<Username>().ok().map(|u| u.username().to_string());
        let mut request_leg = None;
        let mut proven = false;
        if let Some(username) = &username {
            // a username the server has never been given gets its 401 from it; one it has (it expired or its leg was
            // revoked since) is dropped, since the server would still take it
            let Some(leg) = leg_of(username, unix_now()).filter(|leg| !self.is_revoked(leg)) else {
                return !self.users.contains(username);
            };
            request_leg = Some(leg.to_string());
            if !self.users.contains(username) {
                let pass = self.password_of(username, leg);
                // the server is given a name only for a request that proves it knows the name's password (its
                // MESSAGE-INTEGRITY holds), as the client's answer to the 401 does: the server cannot forget a name,
                // so one from a request anyone could send would be kept for the life of the process (SEC-COM-13). A
                // request that does not prove it gets the server's 401, as for a name it does not know.
                if !self.integrity_holds(message, username, &pass) {
                    return true;
                }
                proven = true;
                for server in &mut self.servers {
                    server.add_user(username.clone(), pass.clone());
                }
                let salt = self.pairing(leg).and_then(|pairing| self.pairings.get(pairing));
                if let Some(salt) = salt.cloned() {
                    self.user_salts.insert(username.clone(), salt);
                }
                self.users.insert(username.clone());
            }
        }
        let method = message.method();
        if method == ALLOCATE {
            if let Some(leg) = &request_leg {
                // by leg, not by username: each request for ICE servers gives the leg a new username (SEC-COM-17)
                let (mine, all) = self.allocations_but(&(listen, from), leg);
                if !self.allocations.contains_key(&(listen, from))
                    && (mine >= self.config.max_per_user || all >= self.config.max_allocations)
                {
                    // not whose: the name of a voice's line stands in no log
                    tracing::debug!("TURN allocation refused: over its quota");
                    return false;
                }
            }
        } else if method == CREATE_PERMISSION || method == CHANNEL_BIND {
            let transaction = message.transaction_id();
            let leg = self.allocations.get(&(listen, from)).map(|a| Arc::clone(&a.leg));
            for (_, peer) in message
                .iter_attributes()
                .filter(|(_, a)| a.get_type() == XorPeerAddress::TYPE)
            {
                // one that cannot be read refuses the request: the server may pass over it and take the next
                let Ok(peer) = XorPeerAddress::from_raw(peer) else {
                    return false;
                };
                let peer = peer.addr(transaction);
                if !self.peer_allowed(peer, method == CREATE_PERMISSION, leg.as_deref()) {
                    tracing::debug!("TURN permission refused for {peer}: not a media node's media port");
                    return false;
                }
            }
        } else if method == REFRESH {
            if let Some(a) = self.allocations.get(&(listen, from)) {
                if self.is_revoked(&a.leg) {
                    return false;
                }
            }
        }
        // remembered only for a request that proves the name's password: a name the server knows can be put on a
        // request from any source
        if let (Some(username), Some(leg)) = (username, request_leg) {
            if proven || self.integrity_holds(message, &username, &self.password_of(&username, &leg)) {
                if !self.sign_in(&username, (listen, from)) {
                    tracing::debug!("TURN request refused: its username signed in from too many addresses");
                    return false;
                }
                if method == ALLOCATE {
                    self.asked.insert((listen, from), username);
                }
            }
        }
        true
    }

    /// The allocations of `leg`, and all there are, with those the server is about to make, but for what `client` (the
    /// listener and client of a request) asked for itself: a request sent again is no second one.
    fn allocations_but(&self, client: &(SocketAddr, SocketAddr), leg: &str) -> (usize, usize) {
        let asked = || self.asked.iter().filter(|(key, _)| *key != client);
        // a username that expired since still counts for its leg
        let asked_mine = asked().filter(|(_, username)| leg_of(username, 0) == Some(leg)).count();
        let mine = self.allocations.values().filter(|a| *a.leg == *leg).count();
        (mine + asked_mine, self.allocations.len() + asked().count())
    }

    /// Whether `username` may sign in from `address`: one it did before, or a new one while it has fewer than
    /// [`MAX_ADDRESSES`].
    fn sign_in(&mut self, username: &str, address: (SocketAddr, SocketAddr)) -> bool {
        let known = self.signed_in.entry(username.to_string()).or_default();
        known.contains(&address) || (known.len() < MAX_ADDRESSES && known.insert(address))
    }

    /// Data from a peer arrived at the relay socket `relayed`.
    pub fn handle_peer(&mut self, now: Instant, from: SocketAddr, relayed: SocketAddr, data: &[u8]) {
        let Some(&(listen, client)) = self.relays.get(&relayed) else {
            return;
        };
        let leg = self.allocations.get(&(listen, client)).map(|a| Arc::clone(&a.leg));
        if !self.peer_allowed(from, false, leg.as_deref()) {
            return;
        }
        let Some(transport) = self
            .servers
            .iter()
            .find(|s| s.listen_address() == listen)
            .map(|s| s.transport())
        else {
            return;
        };
        if !self.take_tokens(&(listen, client), data.len(), now) {
            return;
        }
        let tnow = self.clock(now);
        let Some(server) = self.server_at(listen, transport) else {
            return;
        };
        let built = server
            .recv(
                TurnTransmit {
                    data,
                    transport: TransportType::Udp,
                    from,
                    to: relayed,
                },
                tnow,
            )
            .map(|t| t.build());
        if let Some(t) = built {
            self.out.push_back(TurnOutput::Transmit {
                proto: proto_of(t.transport),
                from: t.from,
                to: t.to,
                data: t.data,
            });
        }
        self.poll_servers(now);
    }

    /// The relay socket for the client at `client` of `listen` is bound at `result` (or could not be).
    pub fn relay_allocated(
        &mut self,
        now: Instant,
        listen: SocketAddr,
        proto: Proto,
        client: SocketAddr,
        family: AddressFamily,
        result: Result<SocketAddr, ()>,
    ) {
        let transport = transport_of(proto);
        let tnow = self.clock(now);
        let username = self.asked.remove(&(listen, client));
        let socket = result.map_err(|()| SocketAllocateError::InsufficientCapacity);
        if let (Ok(relayed), Some(username)) = (&socket, username) {
            let leg: Arc<str> = leg_of(&username, unix_now()).unwrap_or_default().into();
            let rate = self.rate();
            self.allocations.insert(
                (listen, client),
                Allocation {
                    username,
                    leg,
                    relayed: Some(*relayed),
                    bucket: Bucket { tokens: rate, at: now },
                },
            );
            self.relays.insert(*relayed, (listen, client));
        }
        let Some(server) = self.server_at(listen, transport) else {
            return;
        };
        server.allocated_socket(transport, listen, client, TransportType::Udp, family, socket, tnow);
        self.poll_servers(now);
    }

    /// A leg left or was removed: its username is refused from now on, and its relays close.
    pub fn revoke_leg(&mut self, now: Instant, leg: &str) {
        self.revoked.insert(leg.into(), now + REVOKED_FOR);
        self.close_leg(now, leg);
    }

    /// The allocations of `leg` end: their relays close.
    fn close_leg(&mut self, _now: Instant, leg: &str) {
        let gone: Vec<(SocketAddr, SocketAddr)> = self
            .allocations
            .iter()
            .filter(|(_, a)| &*a.leg == leg)
            .map(|(k, _)| *k)
            .collect();
        for key in gone {
            if let Some(a) = self.allocations.remove(&key) {
                if let Some(relayed) = a.relayed {
                    self.relays.remove(&relayed);
                    self.out.push_back(TurnOutput::CloseRelay { relayed });
                }
            }
        }
    }

    /// Time passed.
    pub fn handle_timeout(&mut self, now: Instant) {
        self.revoked.retain(|_, until| *until > now);
        self.forget_expired(unix_now());
        self.poll_servers(now);
    }

    /// The addresses of usernames that expired are forgotten: such a name is refused before the server sees it.
    fn forget_expired(&mut self, now_unix: u64) {
        self.signed_in
            .retain(|username, _| leg_of(username, now_unix).is_some());
    }

    pub fn poll_output(&mut self) -> Option<TurnOutput> {
        self.out.pop_front()
    }

    pub fn next_timeout(&self, now: Instant) -> Instant {
        self.next.map_or(now + MAX_WAIT, |t| t.min(now + MAX_WAIT))
    }

    fn rate(&self) -> f64 {
        self.config.max_kbps as f64 * 1000.0 / 8.0
    }

    /// Takes `bytes` from the allocation's bucket; false when it is empty (the data is dropped).
    fn take_tokens(&mut self, key: &(SocketAddr, SocketAddr), bytes: usize, now: Instant) -> bool {
        let rate = self.rate();
        let Some(a) = self.allocations.get_mut(key) else {
            return false;
        };
        let elapsed = now.saturating_duration_since(a.bucket.at).as_secs_f64();
        a.bucket.tokens = (a.bucket.tokens + elapsed * rate).min(rate);
        a.bucket.at = now;
        if a.bucket.tokens < bytes as f64 {
            return false;
        }
        a.bucket.tokens -= bytes as f64;
        true
    }

    /// Something the server sends: to a client from a listener, or to a peer from a relay socket (only a media node,
    /// within the allocation's bandwidth).
    fn send_out(&mut self, now: Instant, proto: Proto, from: SocketAddr, to: SocketAddr, data: Vec<u8>) {
        if let Some(&key) = self.relays.get(&from) {
            let leg = self.allocations.get(&key).map(|a| Arc::clone(&a.leg));
            if !self.peer_allowed(to, false, leg.as_deref()) || !self.take_tokens(&key, data.len(), now) {
                return;
            }
        } else if self.servers.iter().all(|s| s.listen_address() != from) {
            // from a relay socket that was closed (a revoked leg): nothing more for it
            return;
        }
        self.out.push_back(TurnOutput::Transmit { proto, from, to, data });
    }

    fn poll_servers(&mut self, now: Instant) {
        let tnow = self.clock(now);
        let epoch = self.epoch;
        let mut next: Option<Instant> = None;
        let mut sends = Vec::new();
        let mut outs = Vec::new();
        for server in &mut self.servers {
            loop {
                match server.poll(tnow) {
                    TurnServerPollRet::WaitUntil(t) => {
                        let at = epoch + t.saturating_duration_since(turn_server_proto::types::Instant::from_nanos(0));
                        next = Some(next.map_or(at, |n| n.min(at)));
                        break;
                    }
                    TurnServerPollRet::AllocateSocket {
                        transport,
                        listen_addr,
                        client_addr,
                        allocation_transport,
                        family,
                    } => {
                        if allocation_transport != TransportType::Udp {
                            server.allocated_socket(
                                transport,
                                listen_addr,
                                client_addr,
                                allocation_transport,
                                family,
                                Err(SocketAllocateError::InsufficientCapacity),
                                tnow,
                            );
                            continue;
                        }
                        outs.push(TurnOutput::AllocateRelay {
                            listen: listen_addr,
                            proto: proto_of(transport),
                            client: client_addr,
                            family,
                        });
                    }
                    TurnServerPollRet::TcpConnect {
                        relayed_addr,
                        peer_addr,
                        listen_addr,
                        client_addr,
                    } => {
                        // no TCP allocations: a TCP relay to a peer is not offered
                        server.tcp_connected(
                            relayed_addr,
                            peer_addr,
                            listen_addr,
                            client_addr,
                            Err(TcpConnectError::Forbidden),
                            tnow,
                        );
                    }
                    TurnServerPollRet::TcpClose {
                        local_addr,
                        remote_addr,
                    } => {
                        outs.push(TurnOutput::CloseStream {
                            local: local_addr,
                            remote: remote_addr,
                        });
                    }
                    TurnServerPollRet::SocketClose { listen_addr, .. } => {
                        outs.push(TurnOutput::CloseRelay { relayed: listen_addr });
                    }
                }
            }
            while let Some(t) = server.poll_transmit(tnow) {
                sends.push((proto_of(t.transport), t.from, t.to, t.data));
            }
        }
        for out in outs {
            if let TurnOutput::CloseRelay { relayed } = &out {
                if let Some(key) = self.relays.remove(relayed) {
                    // the server forgets the address with its allocation
                    if let Some(ended) = self.allocations.remove(&key) {
                        if let Some(known) = self.signed_in.get_mut(&ended.username) {
                            known.remove(&key);
                        }
                    }
                }
            }
            self.out.push_back(out);
        }
        for (proto, from, to, data) in sends {
            self.send_out(now, proto, from, to, data);
        }
        self.next = next;
    }
}

#[cfg(test)]
mod tests;
