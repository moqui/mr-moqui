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

//! The inbound SMTP listener for hosted and shared mail accounts, behind the edge gateway (the `inbound-smtp` feature;
//! docs/interfaces/Mail-Inbound.md). On while `smtp-server@enabled` is true (plans/archive/Runtime-Config.md §3.2); it listens on
//! `smtp-server@listen-port` (2525) at `smtp-server@listen-host` (default `127.0.0.1`). The listener registry starts,
//! stops and moves it while the server runs (`crate::listeners`, RC8): a new address, protocol or STARTTLS certificate
//! binds it again ([`SmtpBind`]), the rest of its settings apply to the next session ([`SmtpServer::apply`]), and a stop
//! tells its sessions 421 after the grace, or at once.
//!
//! It is the last hop of a gateway (Postfix with Rspamd, or another MTA) that does the internet side: SPF, DKIM, DMARC,
//! spam and virus filtering, queueing and retries. So it is a small RFC 5321 server for that one client: EHLO or HELO,
//! MAIL FROM (SIZE, BODY=8BITMIME, SMTPUTF8), RCPT TO, DATA, RSET, NOOP, QUIT, VRFY (252), HELP, with PIPELINING and
//! ENHANCEDSTATUSCODES; no AUTH, no relay. A connection from an address outside `smtp-server@allowed-addresses` (IPs and
//! CIDRs) gets 554 at connect and is closed. With `smtp-server` `proxy-protocol` each connection comes from a proxy of
//! `proxy-addresses` (`allowed-addresses` while that is empty; any other peer gets the 554) and starts with a PROXY v1 or
//! v2 header, and the address it names must be allowed. An empty allow-list does not start the listener, nor does
//! `proxy-protocol` with no proxy named.
//!
//! The `smtp-server` options:
//! - `protocol="lmtp"` (RFC 2033): LHLO instead of EHLO, and after the data one reply per accepted recipient, by how
//!   its account took the message (stored 250, gone 550, failed 451), so a store that fails for one account does not
//!   make the gateway send the message to all of them again.
//! - `starttls` (RFC 3207), with `require-tls` refusing MAIL before it (530). The certificate is `tls-cert-file` and
//!   `tls-key-file`, else `runtime/cert` by the name asked for or `hostname` (`tls.rs` `smtp_server_config`); with
//!   none the listener does not start. Bytes pipelined after STARTTLS end the session (554), the session starts over
//!   after the handshake, and STARTTLS is not offered again.
//! - `chunking` (RFC 3030, on): `BDAT n [LAST]`, the chunk read as it is (no dot-stuffing); DATA after BDAT is 503.
//! - `dsn` (RFC 3461, off): RET and ENVID on MAIL, NOTIFY and ORCPT on RCPT, checked (501 when they do not parse) and
//!   kept on the envelope; delivery adds `Original-Recipient` and sends a "delivered" report for NOTIFY=SUCCESS.
//!
//! The Received field's `with` is the protocol spoken: SMTP, ESMTP, ESMTPS, LMTP, LMTPS, UTF8SMTP, UTF8LMTPS and so on.
//!
//! On an edge node (`moqui_conf__instance__node_role=front_edge`) the listener takes mail for its local node's accounts and queues it for the
//! local node instead of storing it ([`queue`], plans/archive/Edge-Node.md §5.4).
//!
//! Behind a front node (plans/archive/Edge-Node2.md §4.7, E19) the front's port 25 passes each connection down an edge member's
//! front link, a PROXY v2 header naming the client first: the listener serves it in process ([`serve_tunneled`]) and
//! takes the client from that header, as it came over the member's own authenticated link. A connection to the
//! listener's own port never has a PROXY header read unless `proxy-protocol` is on.
//!
//! Internet mode (`internet`, `smtp-server@internet`; the MTA in moqui on port 25, plans/archive/Edge-Node.md §5.4 E5b) takes mail from
//! any address, with STARTTLS on by default and per-address limits (`max-connections-per-ip`,
//! `connections-per-minute`, 421 past them), and hourly limits (`internet-messages-per-hour`,
//! `internet-bytes-per-hour`) on the messages brought by each client address (IPv6 by its /64), stored or refused once
//! their data was read, and on those stored from each envelope sender, whichever is reached first: a `MAIL` that would go past one is answered 451 4.7.1 (SEC-MAIL-07). Mail counts
//! as its sender's when SPF passed for it, and else as that sender's from the client's network ([`sender_key`]). One
//! network's connections are at most a quarter of `max-connections` ([`NETWORK_SHARE`]), and a connection names an
//! accepted recipient within [`INTERNET_IDLE`]. After the data and before the answer it checks SPF, DKIM, DMARC and ARC
//! (`moqui_mail::auth`) and asks Rspamd (`rspamd-url`, `smtp-server@rspamd-url`) for its verdict: its own
//! `Authentication-Results` and spam fields go on top, any that came claiming its authserv-id, and any spam fields,
//! are removed; a DMARC failure under a reject policy and Rspamd's reject are 550, quarantine and Rspamd's "add
//! header" are spam (Junk). Rspamd not reached fails open (logged, the mail taken as not spam); checks that do not
//! finish in 45 seconds answer 451.
//!
//! `RCPT TO` is answered from the accounts ([`moqui_mail::delivery::find_recipient`]): an address of a
//! hosted or shared account is accepted, any other refused with 550 there, so nothing is accepted that would bounce
//! later. After `DATA` the message is stored once per account ([`moqui_mail::delivery::deliver`]); a store
//! that fails, or no request worker free, answers 451 so the gateway tries again, and the accounts that took it the
//! first time do not store it twice. Both run on a request worker with authorization disabled.
//!
//! Limits: `smtp-server` `max-message-size` bytes (advertised as SIZE; a larger message is read to its end and refused with
//! 552), an address of RFC 5321's lengths (501), `smtp-server` `max-recipients` a message (452 after), `smtp-server` `max-connections` at once (421 after), `smtp-server` `command-timeout`
//! seconds for each command line or data chunk, `smtp-server` `session-timeout` seconds for a whole connection. Each session's
//! outcome is logged, with its addresses and sizes, never the message.

// hemp: framework:interface/MailServers
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use moqui_core::context::{Error as CoreError, ExecutionContextFactory};
use moqui_lib::error::Error;
use moqui_lib::http::SendFailure;
use moqui_mail::delivery::{self as inbound, Envelope, Options, Outcome, RecipientDsn, Recipients};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_rustls::TlsAcceptor;

use crate::held::Held;
use crate::proxy_header::ProxyError;

#[path = "smtp_queue.rs"]
mod queue;

/// The longest command line, with its CRLF. RFC 5321 asks for 512; extensions make it longer.
const MAX_COMMAND: usize = 4096;
/// The octets of an address: RFC 5321's path of 256 with its angle brackets (4.5.3.1.3), so its domain is under 255 too. A
/// longer one is refused, never cut: what checks the mail is told each address whole.
const MAX_ADDRESS: usize = 254;
/// The bytes of one message's recipients as the headers Rspamd is asked with, where it is asked; the next recipient is
/// answered 452, so the sender names it in another message. A hundred of the longest fit, and with the other headers they
/// stay under what a request may have (`resource-facade@outbound-max-header-bytes`, 64 KiB) and what Rspamd reads (80 KiB).
const RSPAMD_RECIPIENTS: usize = 48 * 1024;
/// A data line is read in chunks of at most this many bytes.
const DATA_CHUNK: usize = 64 * 1024;
/// Commands answered with a syntax or sequence error before the connection is closed (an unknown recipient is one only in
/// internet mode: a gateway checks its recipients one by one, a peer on the internet that does may be harvesting).
const MAX_ERRORS: usize = 20;
/// In internet mode, the messages one connection may bring; the next `MAIL` is answered 421 and the peer connects again
/// (SEC-MAIL-07).
const MAX_INTERNET_MESSAGES: usize = 100;
/// In internet mode, the bytes of the messages one connection may bring, as [`MAX_INTERNET_MESSAGES`] (SEC-MAIL-07).
const MAX_INTERNET_BYTES: usize = 256 * 1024 * 1024;
/// In internet mode, how long a connection may take until its first accepted recipient, and after each message until the
/// next one's: a sender that has mail names it at once.
const INTERNET_IDLE: Duration = Duration::from_secs(60);
/// In internet mode, the part of `max-connections` one network's addresses hold together (one in this many): a large
/// sender's hosts share it, and other senders keep room.
const NETWORK_SHARE: usize = 4;
/// The window of the internet mode's hourly limits.
const HOUR: Duration = Duration::from_secs(3600);
/// An hourly window keeps its counts in steps of this long, so it holds at most 61 of them whatever the traffic.
const HOUR_STEP: Duration = Duration::from_secs(60);

/// A connection's bytes: TCP, then TLS after STARTTLS.
pub(crate) trait Io: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// The address the listener is on, kept on the factory for `Server::smtp_address`.
#[derive(Default)]
pub struct SmtpAddress(std::sync::Mutex<Option<SocketAddr>>);

impl SmtpAddress {
    pub(crate) fn get(&self) -> Option<SocketAddr> {
        *moqui_lib::sync::lock(&self.0)
    }

    fn set(&self, address: Option<SocketAddr>) {
        *moqui_lib::sync::lock(&self.0) = address;
    }
}

/// An allowed address or network: `10.0.0.5`, `10.0.0.0/8`, `fd00::/8`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllowedNet {
    network: IpAddr,
    prefix: u8,
}

impl AllowedNet {
    /// The addresses and networks of `smtp-server@{name}`, whose text is `list`, separated by commas or spaces.
    fn parse_list(name: &str, list: &str) -> Result<Vec<Self>, Error> {
        list.split([',', ' '])
            .filter(|entry| !entry.trim().is_empty())
            .map(Self::parse)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|text| Error::new(format!("smtp-server@{name}: {text}")))
    }

    /// # Errors
    ///
    /// Returns why when `text` is not an address or a network.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let (address, prefix) = match text.split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text, None),
        };
        let network: IpAddr = address
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse()
            .map_err(|_| format!("{text} is not an IP address or network"))?;
        let network = network.to_canonical();
        let width = if network.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(prefix) => prefix
                .trim()
                .parse::<u8>()
                .ok()
                .filter(|prefix| *prefix <= width)
                .ok_or_else(|| format!("{text} has no valid prefix length"))?,
            None => width,
        };
        Ok(Self { network, prefix })
    }

    #[must_use]
    pub fn contains(&self, address: IpAddr) -> bool {
        match (self.network, address.to_canonical()) {
            (IpAddr::V4(network), IpAddr::V4(address)) => {
                let mask = u32::MAX.checked_shl(32 - u32::from(self.prefix)).unwrap_or(0);
                u32::from(network) & mask == u32::from(address) & mask
            }
            (IpAddr::V6(network), IpAddr::V6(address)) => {
                let mask = u128::MAX.checked_shl(128 - u32::from(self.prefix)).unwrap_or(0);
                u128::from(network) & mask == u128::from(address) & mask
            }
            _ => false,
        }
    }
}

/// Networks as text, for the log.
fn nets_text(nets: &[AllowedNet]) -> String {
    nets.iter()
        .map(|net| format!("{}/{}", net.network, net.prefix))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The listener's settings, from the conf's `smtp-server`. The listener registry binds again for a change of what
/// [`SmtpConfig::bind`] takes and applies the rest to new sessions, each of which keeps the settings it started with
/// (plans/archive/Runtime-Config.md §3.1, RC8).
#[derive(Clone, Debug, PartialEq)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    /// The name in the greeting, EHLO and the Received field.
    pub hostname: String,
    pub allowed: Vec<AllowedNet>,
    pub max_message: usize,
    pub max_recipients: usize,
    pub max_connections: usize,
    pub command_timeout: Duration,
    pub session_timeout: Duration,
    pub proxy_protocol: bool,
    /// The proxies whose PROXY header is believed, the only peers taken while `proxy_protocol` is on.
    pub proxies: Vec<AllowedNet>,
    /// The plus-addressing characters; empty for none.
    pub plus_separator: String,
    pub spam_headers: Vec<String>,
    pub authserv_id: String,
    /// LMTP (RFC 2033) instead of SMTP: LHLO, and a reply per recipient after the data.
    pub lmtp: bool,
    /// STARTTLS is offered.
    pub starttls: bool,
    /// MAIL before STARTTLS is refused.
    pub require_tls: bool,
    /// The certificate and key files; both empty for `runtime/cert`.
    pub tls_cert_file: String,
    pub tls_key_file: String,
    /// CHUNKING (RFC 3030, BDAT).
    pub chunking: bool,
    /// DSN (RFC 3461).
    pub dsn: bool,
    /// Mail from the internet (`internet`, `smtp-server@internet`): the MTA in moqui's port 25. None behind a gateway.
    pub internet: Option<Internet>,
}

/// The internet mode's settings (plans/archive/Edge-Node.md §5.4, E5b).
#[derive(Clone)]
pub struct Internet {
    /// The most connections at once from one address.
    pub max_per_ip: usize,
    /// The most new connections a minute from one address.
    pub per_minute: usize,
    /// Rspamd's HTTP API, empty for no spam check.
    pub rspamd_url: String,
    /// The spam verdict fields this listener writes (its `spam-headers`, else `X-Spam-Flag` and `X-Spam-Status`); any
    /// that came with the message are removed.
    pub spam_fields: Vec<String>,
    /// Fixed DNS records instead of the resolver's (a test's).
    pub records: Option<Arc<moqui_mail::dns::Records>>,
    /// The messages one connection may bring ([`MAX_INTERNET_MESSAGES`]).
    pub max_messages: usize,
    /// The bytes of the messages one connection may bring ([`MAX_INTERNET_BYTES`]).
    pub max_bytes: usize,
    /// The messages stored in an hour from one client address, and from one envelope sender
    /// (`internet-messages-per-hour`).
    pub messages_per_hour: u64,
    /// The bytes of those messages (`internet-bytes-per-hour`).
    pub bytes_per_hour: u64,
}

/// Two readings of the conf are the same settings: a test's fixed DNS records count by identity.
impl PartialEq for Internet {
    fn eq(&self, other: &Self) -> bool {
        let records = match (&self.records, &other.records) {
            (None, None) => true,
            (Some(mine), Some(theirs)) => Arc::ptr_eq(mine, theirs),
            _ => false,
        };
        records
            && self.max_per_ip == other.max_per_ip
            && self.per_minute == other.per_minute
            && self.rspamd_url == other.rspamd_url
            && self.spam_fields == other.spam_fields
            && self.max_messages == other.max_messages
            && self.max_bytes == other.max_bytes
            && self.messages_per_hour == other.messages_per_hour
            && self.bytes_per_hour == other.bytes_per_hour
    }
}

impl std::fmt::Debug for Internet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Internet")
            .field("max_per_ip", &self.max_per_ip)
            .field("per_minute", &self.per_minute)
            .field("rspamd_url", &self.rspamd_url)
            .field("spam_fields", &self.spam_fields)
            .field("max_messages", &self.max_messages)
            .field("max_bytes", &self.max_bytes)
            .field("messages_per_hour", &self.messages_per_hour)
            .field("bytes_per_hour", &self.bytes_per_hour)
            .finish_non_exhaustive()
    }
}

/// The startup report's name for the listener.
pub(crate) const LISTENER: &str = "SMTP";

/// The host and port the listener binds, from the conf's `smtp-server` `enabled`, `listen-host` and `listen-port`, by
/// `setting` (an attribute of `smtp-server`, expanded): read the same way by [`SmtpConfig::from_setting`] and by the port
/// check before the framework is built. None while the switch is not on.
///
/// # Errors
///
/// Returns an error when the switch is on and the port is not one (an empty one is a retired value the boot refuses).
pub(crate) fn listen_target_by(setting: &dyn Fn(&str) -> String) -> Result<Option<(String, u16)>, Error> {
    if !moqui_core::context::conf_env::switch_on(&setting("enabled")) {
        return Ok(None);
    }
    let port_text = setting("listen-port");
    let port: u16 = port_text.trim().parse().map_err(|_| {
        Error::new(format!(
            "smtp-server@listen-port \"{}\" is not a port (set smtp-server@enabled=\"false\" to keep it closed)",
            port_text.trim()
        ))
    })?;
    let host = match setting("listen-host") {
        host if !host.is_empty() => host,
        _ => "127.0.0.1".to_string(),
    };
    Ok(Some((host, port)))
}

/// What a running listener cannot take in place (plans/archive/Runtime-Config.md §3.1, RC8): its address, its protocol, and
/// its STARTTLS certificate, which is read when it binds (`tls.rs` `smtp_server_config`). A change of any of them binds
/// it again; every other setting applies to the next session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SmtpBind {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) lmtp: bool,
    /// None while STARTTLS is not offered.
    pub(crate) tls: Option<SmtpTls>,
}

/// Where the STARTTLS certificate comes from: its files, or while they are not set, `runtime/cert` by the name asked
/// for or `cert_name` (the hostname).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SmtpTls {
    pub(crate) cert_file: String,
    pub(crate) key_file: String,
    /// The hostname a certificate in `runtime/cert` is found by; empty when the files are set.
    pub(crate) cert_name: String,
}

impl SmtpConfig {
    /// What of these settings needs a new bind ([`SmtpBind`]).
    pub(crate) fn bind(&self) -> SmtpBind {
        let tls = self.starttls.then(|| {
            let files = !self.tls_cert_file.is_empty() || !self.tls_key_file.is_empty();
            SmtpTls {
                cert_file: self.tls_cert_file.clone(),
                key_file: self.tls_key_file.clone(),
                cert_name: if files { String::new() } else { self.hostname.clone() },
            }
        });
        SmtpBind {
            host: self.host.clone(),
            port: self.port,
            lmtp: self.lmtp,
            tls,
        }
    }

    /// The settings of the conf's `smtp-server`, each attribute read by `setting` (trimmed, empty when left out), while
    /// its `enabled` is true, else none. `edge_node`: this node is an edge node, whose empty `authserv-id` is the
    /// hostname; `http_host`: the webroot webapp's `http-host`, the hostname while `hostname` is empty.
    ///
    /// # Errors
    ///
    /// Returns why the listener cannot start: a port that does not parse, an allow-list that is empty or does not
    /// parse, `proxy-protocol` with no proxy named, a protocol other than smtp or lmtp, `require-tls` without `starttls`.
    pub(crate) fn from_setting(
        setting: &dyn Fn(&str) -> String,
        edge_node: bool,
        http_host: &str,
    ) -> Result<Option<Self>, Error> {
        let number = |name: &str, default: u64| {
            setting(name)
                .parse::<u64>()
                .ok()
                .filter(|value| *value > 0)
                .unwrap_or(default)
        };
        let count = |name: &str, default: usize| usize::try_from(number(name, default as u64)).unwrap_or(default);
        let flag = |name: &str, default: bool| match setting(name).trim().to_ascii_lowercase().as_str() {
            "true" | "y" | "yes" | "1" => true,
            "false" | "n" | "no" | "0" => false,
            _ => default,
        };
        let Some((host, port)) = listen_target_by(setting)? else {
            return Ok(None);
        };
        let allowed = AllowedNet::parse_list("allowed-addresses", &setting("allowed-addresses"))?;
        let internet = flag("internet", false);
        if allowed.is_empty() && !internet {
            return Err(Error::new(
                "smtp-server@allowed-addresses is empty: name the edge gateway's addresses (127.0.0.1 for a gateway on \
                 this host)",
            ));
        }
        let proxy_protocol = flag("proxy-protocol", false);
        let mut proxies = AllowedNet::parse_list("proxy-addresses", &setting("proxy-addresses"))?;
        if proxy_protocol && proxies.is_empty() {
            // the allow-list names the proxy beside the clients
            proxies.clone_from(&allowed);
        }
        if proxy_protocol && proxies.is_empty() {
            return Err(Error::new(
                "smtp-server@proxy-protocol is on but no proxy is named: set smtp-server@proxy-addresses to the \
                 addresses the proxy connects from",
            ));
        }
        let hostname = match setting("hostname") {
            name if !name.is_empty() => name,
            _ => match http_host.trim() {
                "" => "localhost".to_string(),
                name => name.to_string(),
            },
        };
        let lmtp = match setting("protocol").trim().to_ascii_lowercase().as_str() {
            "" | "smtp" => false,
            "lmtp" => true,
            other => return Err(Error::new(format!("smtp-server protocol {other} is not smtp or lmtp"))),
        };
        let starttls = flag("starttls", internet);
        let require_tls = flag("require-tls", false);
        if require_tls && !starttls {
            return Err(Error::new(
                "smtp-server require-tls is on but starttls is off: no client could send mail",
            ));
        }
        let list = |name: &str| -> Vec<String> {
            setting(name)
                .split(',')
                .map(str::trim)
                .filter(|entry| !entry.is_empty())
                .map(str::to_string)
                .collect()
        };
        let mut spam_headers = list("spam-headers");
        // empty on an edge node or in internet mode: the hostname, as delivery reads it (moqui_mail::delivery)
        let mut authserv_id = setting("authserv-id");
        if authserv_id.is_empty() && (internet || edge_node) {
            authserv_id.clone_from(&hostname);
        }
        let internet = internet.then(|| {
            // the verdict fields are this listener's own: it writes them, and reads them as the gateway's were read
            if spam_headers.is_empty() {
                spam_headers = vec!["X-Spam-Flag".to_string(), "X-Spam-Status".to_string()];
            }
            Internet {
                max_per_ip: count("max-connections-per-ip", 5),
                per_minute: count("connections-per-minute", 30),
                rspamd_url: setting("rspamd-url"),
                spam_fields: spam_headers.clone(),
                records: None,
                max_messages: MAX_INTERNET_MESSAGES,
                max_bytes: MAX_INTERNET_BYTES,
                messages_per_hour: number("internet-messages-per-hour", 1000),
                bytes_per_hour: number("internet-bytes-per-hour", 1 << 30),
            }
        });
        Ok(Some(Self {
            host,
            port,
            hostname,
            allowed,
            max_message: count("max-message-size", 25 * 1024 * 1024),
            max_recipients: count("max-recipients", 100),
            max_connections: count("max-connections", 20),
            command_timeout: Duration::from_secs(number("command-timeout", 300)),
            session_timeout: Duration::from_secs(number("session-timeout", 1800)),
            proxy_protocol,
            proxies,
            plus_separator: inbound::plus_separator(&setting("plus-separator")),
            spam_headers,
            authserv_id,
            lmtp,
            starttls,
            require_tls,
            tls_cert_file: setting("tls-cert-file"),
            tls_key_file: setting("tls-key-file"),
            chunking: flag("chunking", true),
            dsn: flag("dsn", false),
            internet,
        }))
    }

    /// Whether a connection of `peer` to the listener's port is taken: a named proxy with `proxy-protocol` on, else a
    /// client it allows ([`SmtpConfig::allows`]).
    fn takes_peer(&self, peer: IpAddr) -> bool {
        if self.proxy_protocol {
            self.proxies.iter().any(|net| net.contains(peer))
        } else {
            self.allows(peer)
        }
    }

    /// Whether mail from the client `address` is taken: one in `allowed-addresses`, or in internet mode with none named,
    /// any.
    fn allows(&self, address: IpAddr) -> bool {
        (self.internet.is_some() && self.allowed.is_empty()) || self.allowed.iter().any(|net| net.contains(address))
    }
}

/// A running listener (plans/archive/Runtime-Config.md §3.1, RC8). Its stop begins with [`SmtpServer::begin_stop`]: it takes no
/// new connection and lets its port go at once, and its sessions are answered 421 at their next command after the
/// grace, or at once. Dropped, it stops at once.
pub struct SmtpServer {
    address: SocketAddr,
    /// The settings new sessions take, which [`SmtpServer::apply`] replaces.
    live: Arc<ArcSwap<SmtpConfig>>,
    /// Turns true when it takes no more connections: its accept loop ends and lets its port go.
    accept: watch::Sender<bool>,
    /// Turns true when its sessions are told 421 and end.
    sessions: watch::Sender<bool>,
    held: Arc<Held>,
}

impl SmtpServer {
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Take new settings in place: each session after this reads them (its address, protocol and certificate are
    /// [`SmtpBind`]'s, which need a new bind).
    pub(crate) fn apply(&self, config: &SmtpConfig) {
        self.live.store(Arc::new(config.clone()));
    }

    /// Stop taking connections now, and tell the sessions 421 after `grace`, or at once with none; never waits. A
    /// stop already begun keeps its grace.
    pub(crate) fn begin_stop(&self, grace: Option<Duration>) {
        self.accept.send_replace(true);
        let Some(grace) = grace else {
            self.sessions.send_replace(true);
            return;
        };
        let sessions = self.sessions.clone();
        crate::edge::handle().spawn(async move {
            let mut told = sessions.subscribe();
            tokio::select! {
                () = tokio::time::sleep(grace) => {}
                _ = told.wait_for(|told| *told) => {}
            }
            sessions.send_replace(true);
        });
    }

    /// What tells its sessions 421 now, also once a stop has begun with a grace.
    pub(crate) fn end_now_handle(&self) -> Arc<dyn Fn() + Send + Sync> {
        let sessions = self.sessions.clone();
        Arc::new(move || {
            sessions.send_replace(true);
        })
    }

    /// Wait up to `wait`, its stop begun, until its port is let go; false when it was not by then.
    pub(crate) fn released(&self, wait: Duration) -> bool {
        self.held.released(wait)
    }

    /// Wait up to `wait`, its stop begun, until its accept loop and every session it took have ended.
    pub(crate) fn finished(&self, wait: Duration) -> bool {
        self.held.finished(wait)
    }

    /// The sessions it holds now.
    pub(crate) fn sessions(&self) -> usize {
        self.held.connections()
    }
}

impl Drop for SmtpServer {
    fn drop(&mut self) {
        self.accept.send_replace(true);
        self.sessions.send_replace(true);
        // a send to its port is no longer mail to this node itself (a new bind of the same port noted it again)
        moqui_mail::auth::forget_own_listener(self.address.port());
    }
}

/// The STARTTLS acceptor of `bind`, read from its certificate now; none while STARTTLS is not offered.
///
/// # Errors
///
/// Returns why when STARTTLS is on and no certificate loads: the listener does not start.
pub(crate) fn tls_acceptor(runtime_dir: &std::path::Path, bind: &SmtpBind) -> Result<Option<TlsAcceptor>, Error> {
    let Some(tls) = &bind.tls else {
        return Ok(None);
    };
    let server_config = crate::tls::smtp_server_config(runtime_dir, &tls.cert_name, &tls.cert_file, &tls.key_file)
        .map_err(|err| Error::new(format!("the SMTP listener has starttls on, but {err}")))?;
    Ok(Some(TlsAcceptor::from(Arc::new(server_config))))
}

/// Serve `listener`, bound to `config`'s address, as `factory`'s SMTP listener with the settings `config` and the
/// STARTTLS acceptor `tls` ([`tls_acceptor`]): the listener registry's start (plans/archive/Runtime-Config.md RC8). Keeps the
/// address `Server::smtp_address` answers and the taker of the front link's tunnels; [`now_off`] lets go of them.
///
/// # Errors
///
/// Returns an error when the listener has no address.
pub(crate) fn serve_on(
    factory: &Arc<ExecutionContextFactory>,
    listener: TcpListener,
    config: &SmtpConfig,
    tls: Option<TlsAcceptor>,
) -> Result<SmtpServer, Error> {
    let config = config.clone();
    let address = listener
        .local_addr()
        .map_err(|err| Error::new("the SMTP listener has no address").with_source(err))?;
    let edge_mode = moqui_core::edge::settings(factory).edge_node();
    let all_in_one = moqui_core::edge::settings(factory).all_in_one();
    if config.authserv_id.is_empty() && !edge_mode {
        tracing::warn!(
            "smtp-server@authserv-id is empty: Authentication-Results fields are kept as they came, the gateway's not told \
             from a forged one"
        );
    }
    tracing::info!(
        "{} listener on {address} for {}, from {}{}{}",
        match (config.lmtp, config.internet.is_some()) {
            (true, _) => "LMTP",
            (false, true) => "SMTP (internet)",
            (false, false) => "SMTP",
        },
        if edge_mode {
            "the local node's hosted and shared accounts, queued for it"
        } else if all_in_one {
            "hosted and shared accounts, and the paired node's queued for it"
        } else {
            "hosted and shared accounts"
        },
        if config.allowed.is_empty() {
            "any address".to_string()
        } else {
            nets_text(&config.allowed)
        },
        if config.proxy_protocol {
            format!(" through PROXY of {}", nets_text(&config.proxies))
        } else {
            String::new()
        },
        match (config.starttls, config.require_tls) {
            (true, true) => ", STARTTLS required",
            (true, false) => ", STARTTLS offered",
            _ => "",
        }
    );
    let live = Arc::new(ArcSwap::from_pointee(config));
    let (accept, accepting) = watch::channel(false);
    let (sessions, told) = watch::channel(false);
    let stops = Stops {
        accept: accepting,
        sessions: told,
        held: Arc::new(Held::default()),
    };
    let held = Arc::clone(&stops.held);
    if edge_mode {
        let backend = queue::QueueBackend::new(Arc::downgrade(factory));
        run(factory, listener, shared(Arc::clone(&live), tls, backend), stops);
    } else if all_in_one {
        // by owner (plans/archive/Edge-Node.md §10): the server's own accounts here, the paired node's queued for it
        let backend = queue::SplitBackend::new(Arc::downgrade(factory));
        run(factory, listener, shared(Arc::clone(&live), tls, backend), stops);
    } else {
        let backend = FactoryBackend {
            factory: Arc::downgrade(factory),
        };
        run(factory, listener, shared(Arc::clone(&live), tls, backend), stops);
    }
    factory.extension(|_| SmtpAddress::default()).set(Some(address));
    // a send to it is mail to this node itself, which the node DKIM-signs and verifies (moqui-mail auth.rs)
    moqui_mail::auth::note_own_listener(address.port());
    Ok(SmtpServer {
        address,
        live,
        accept,
        sessions,
        held,
    })
}

/// The SMTP listener is off, or its start failed (plans/archive/Runtime-Config.md §3.1, off means closed): the address
/// `Server::smtp_address` answers and the taker of a front link's tunnels go, so the edge node's offer and a front's
/// tunnels see no listener. The listener registry's SMTP entry tells it after each action that leaves nothing running.
pub(crate) fn now_off(factory: &ExecutionContextFactory) {
    if let Some(address) = factory.extension_if_present::<SmtpAddress>() {
        address.set(None);
    }
    if let Some(tunnels) = factory.extension_if_present::<SmtpTunnels>() {
        *moqui_lib::sync::lock(&tunnels.0) = None;
    }
}

/// Whether `factory`'s SMTP listener runs now: what the edge node's offer and Hello say of its mail (plans/archive/Runtime-Config.md
/// RC8), as the listener registry last left it.
#[cfg(feature = "edge")]
pub(crate) fn running(factory: &ExecutionContextFactory) -> bool {
    factory
        .extension_if_present::<SmtpAddress>()
        .is_some_and(|address| address.get().is_some())
}

/// What a running listener's loop and sessions stop on, and what counts them.
struct Stops {
    accept: watch::Receiver<bool>,
    sessions: watch::Receiver<bool>,
    held: Arc<Held>,
}

/// The answer to `RCPT TO`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RcptAnswer {
    /// The account it goes to.
    Local(String),
    Unknown,
    TempFail(String),
    /// The account keeps its mailbox quota of mail or more: 452, and the sender tries again later (SEC-MAIL-07).
    OverQuota,
    /// The paired node's queue is past its share for mail (`edge@queue-mail-percent`): 452 4.3.1, and the sender
    /// tries again later (SEC-MAIL-86).
    QueueFull,
}

/// The answer for the server's own account `account`: [`RcptAnswer::OverQuota`] when it is over its mailbox quota
/// ([`inbound::over_quota`]), else [`RcptAnswer::Local`].
pub(crate) fn own_account_answer(facade: &moqui_core::entity::EntityFacade, account: String) -> RcptAnswer {
    match inbound::over_quota(facade, &account) {
        Ok(true) => RcptAnswer::OverQuota,
        Ok(false) => RcptAnswer::Local(account),
        Err(err) => RcptAnswer::TempFail(err.to_string()),
    }
}

/// What became of a message in one account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccountResult {
    /// Stored, or it had it already.
    Stored,
    /// The account was removed after `RCPT TO`.
    Gone,
    /// The store failed: 451, and the gateway tries again.
    Failed,
}

/// Each account's result of a message.
pub(crate) type AccountResults = Vec<(String, AccountResult)>;

/// The answer after `DATA` or the last `BDAT`.
pub(crate) enum DataAnswer {
    /// Delivered to the accounts, each with its result; the text is for the session log.
    Stored {
        accounts: Vec<(String, AccountResult)>,
        summary: String,
    },
    /// Not delivered at all (no request worker free): 451 for every recipient.
    TempFail(String),
    Rejected(String),
}

/// A message after `DATA`.
pub(crate) struct Message {
    pub(crate) raw: Vec<u8>,
    pub(crate) envelope: Envelope,
    pub(crate) recipients: Vec<Recipients>,
    /// The plus-addressing characters (`plus-separator`) and what the listener trusts (its `authserv-id` and spam
    /// fields), as the session's settings had them: they apply in place, so the backend holds none of its own.
    pub(crate) delimiters: String,
    pub(crate) options: Options,
}

/// Where the listener finds accounts and stores mail; the factory's, or a test's.
pub(crate) trait Backend: Send + Sync + 'static {
    /// The account `address` goes to, a plus tag cut at any of `delimiters`.
    fn recipient(&self, address: String, delimiters: String) -> impl Future<Output = RcptAnswer> + Send;
    fn deliver(&self, message: Message) -> impl Future<Output = DataAnswer> + Send;
}

struct FactoryBackend {
    factory: Weak<ExecutionContextFactory>,
}

impl Backend for FactoryBackend {
    async fn recipient(&self, address: String, delimiters: String) -> RcptAnswer {
        let found = crate::worker::on_pool_without_authz(&self.factory, move |factory| {
            let facade = factory
                .entity()
                .ok_or_else(|| CoreError::new("the entity facade is not ready"))?;
            let found = inbound::find_recipient(&facade, &address, &delimiters).map_err(CoreError::from)?;
            Ok(found.map(|account| own_account_answer(&facade, account)))
        })
        .await;
        match found {
            Ok(Some(answer)) => answer,
            Ok(None) => RcptAnswer::Unknown,
            Err(err) => RcptAnswer::TempFail(err.message().to_string()),
        }
    }

    async fn deliver(&self, message: Message) -> DataAnswer {
        let delivered = crate::worker::on_pool_without_authz(&self.factory, move |factory| {
            let facade = factory
                .entity()
                .ok_or_else(|| CoreError::new("the entity facade is not ready"))?;
            Ok(deliver_own(
                &facade,
                &message.raw,
                &message.envelope,
                &message.recipients,
                &message.options,
            ))
        })
        .await;
        match delivered {
            Err(err) => DataAnswer::TempFail(err.message().to_string()),
            Ok(Err(text)) => DataAnswer::Rejected(text),
            Ok(Ok((accounts, summary))) => DataAnswer::Stored { accounts, summary },
        }
    }
}

/// Deliver `raw` to the server's own accounts of `groups` (`moqui_mail::delivery::deliver`): each account's result and
/// the summary for the session log; `Err` when the message is refused (not a message), answered 554.
fn deliver_own(
    facade: &moqui_core::entity::EntityFacade,
    raw: &[u8],
    envelope: &Envelope,
    groups: &[Recipients],
    options: &Options,
) -> Result<(AccountResults, String), String> {
    let report = inbound::deliver(facade, raw, envelope, groups, options)?;
    let described: Vec<String> = report
        .deliveries
        .iter()
        .map(|delivery| match &delivery.result {
            Ok(Outcome::Stored { email_message_id, junk }) => format!(
                "account {} stored it as {email_message_id}{}",
                delivery.email_account_id,
                if *junk { " in Junk" } else { "" }
            ),
            Ok(Outcome::Duplicate) => format!("account {} had it", delivery.email_account_id),
            Ok(Outcome::Gone) => format!("account {} is gone", delivery.email_account_id),
            Err(_) => format!("account {} failed", delivery.email_account_id),
        })
        .collect();
    let summary = format!(
        "{}; spam {}; {}",
        described.join(", "),
        if report.spam { "yes" } else { "no" },
        if report.authentication.is_empty() {
            "no Authentication-Results"
        } else {
            report.authentication.as_str()
        }
    );
    let accounts = report
        .deliveries
        .iter()
        .map(|delivery| {
            let result = match &delivery.result {
                Ok(Outcome::Stored { .. } | Outcome::Duplicate) => AccountResult::Stored,
                Ok(Outcome::Gone) => AccountResult::Gone,
                Err(_) => AccountResult::Failed,
            };
            (delivery.email_account_id.clone(), result)
        })
        .collect();
    Ok((accounts, summary))
}

struct Shared<B> {
    /// The settings each new session takes; a session keeps the ones it started with.
    config: Arc<ArcSwap<SmtpConfig>>,
    tls: Option<TlsAcceptor>,
    backend: B,
    active: AtomicUsize,
    sessions: AtomicU64,
    /// In internet mode, each address's connections open now, its recent connection times and its last hour's mail.
    per_ip: std::sync::Mutex<std::collections::HashMap<IpAddr, PerIp>>,
    /// In internet mode, each network's connections open now ([`network_of`], [`NETWORK_SHARE`]).
    per_network: moqui_lib::source_guard::SourceSlots,
    /// In internet mode, each envelope sender's last hour of mail, by [`sender_key`].
    per_sender: std::sync::Mutex<std::collections::HashMap<String, Hourly>>,
}

/// One address's connections, for the internet mode's limits.
#[derive(Default)]
struct PerIp {
    open: usize,
    recent: std::collections::VecDeque<Instant>,
    hour: Hourly,
}

/// The messages and bytes stored in the last hour, in steps of [`HOUR_STEP`]: (step start, messages, bytes).
#[derive(Default)]
struct Hourly(std::collections::VecDeque<(Instant, u64, u64)>);

impl Hourly {
    /// Forget the steps that started more than an hour before `now`.
    fn expire(&mut self, now: Instant) {
        while self.0.front().is_some_and(|(at, _, _)| now.duration_since(*at) >= HOUR) {
            self.0.pop_front();
        }
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Why one more message of `size` bytes would go past `internet`'s hourly limits, or none.
    fn over(&mut self, now: Instant, internet: &Internet, size: u64) -> Option<String> {
        self.expire(now);
        let (messages, bytes) = self.0.iter().fold((0u64, 0u64), |(messages, bytes), (_, m, b)| {
            (messages + m, bytes.saturating_add(*b))
        });
        if messages.saturating_add(1) > internet.messages_per_hour {
            return Some(format!(
                "{messages} messages in the last hour (internet-messages-per-hour)"
            ));
        }
        if bytes.saturating_add(size) > internet.bytes_per_hour {
            return Some(format!("{bytes} bytes in the last hour (internet-bytes-per-hour)"));
        }
        None
    }

    /// Count a message of `size` bytes at `now`.
    fn charge(&mut self, now: Instant, size: u64) {
        self.expire(now);
        match self.0.back_mut() {
            Some((at, messages, bytes)) if now.duration_since(*at) < HOUR_STEP => {
                *messages += 1;
                *bytes = bytes.saturating_add(size);
            }
            _ => self.0.push_back((now, 1, size)),
        }
    }
}

/// The answer to mail past the internet mode's hourly limits.
const OVER_HOUR: &str = "451 4.7.1 Too much mail from this address in the last hour, try again later";

/// The key an envelope sender is limited by: its address in lower case, none for the null reverse path (a bounce has
/// no sender to count; its client address still is). Anyone can name a sender, so mail counts as the address's only when
/// SPF passed for it (`unproven` none); any other counts as the address from the client's network, `unproven`.
fn sender_key(mail_from: &str, unproven: Option<IpAddr>) -> Option<String> {
    let address = mail_from.trim();
    if address.is_empty() {
        return None;
    }
    let address = address.to_ascii_lowercase();
    Some(match unproven {
        None => address,
        // a space is in no address, so this is never another's key
        Some(client) => format!("{address} from {}", network_of(client)),
    })
}

/// The network of an address, by its first one: an IPv4 address's /24, an IPv6 address's /48, as one site or one mail
/// service's hosts share.
fn network_of(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V4(v4) => IpAddr::V4(std::net::Ipv4Addr::from(u32::from(v4) & !0xff)),
        IpAddr::V6(v6) => IpAddr::V6(std::net::Ipv6Addr::from(u128::from(v6) >> 80 << 80)),
    }
}

/// A connection counted against its address's limit and its network's, given back on drop.
struct IpSlot<'a> {
    _network: Option<moqui_lib::source_guard::SourceSlot>,
    per_ip: &'a std::sync::Mutex<std::collections::HashMap<IpAddr, PerIp>>,
    ip: IpAddr,
}

impl Drop for IpSlot<'_> {
    fn drop(&mut self) {
        let mut map = moqui_lib::sync::lock(self.per_ip);
        if let Some(entry) = map.get_mut(&self.ip) {
            entry.open = entry.open.saturating_sub(1);
            entry.hour.expire(Instant::now());
            if entry.open == 0 && entry.recent.is_empty() && entry.hour.is_empty() {
                map.remove(&self.ip);
            }
        }
    }
}

/// The key an address is limited by: an IPv4 address itself, an IPv6 address by its /64 (one site's or host's
/// prefix, which hands its hosts any address in it).
fn limit_key(ip: IpAddr) -> IpAddr {
    moqui_lib::source_guard::source_key(ip)
}

/// Count a connection from `ip` against the internet mode's limits: none when it is over one of them (why). A client
/// named in `allowed-addresses` has no network share, only its address's limits.
fn take_ip_slot<'a, B>(
    shared: &'a Shared<B>,
    config: &SmtpConfig,
    internet: &Internet,
    ip: IpAddr,
) -> Result<IpSlot<'a>, String> {
    let per_ip = &shared.per_ip;
    let network = if config.allowed.is_empty() {
        let share = (config.max_connections / NETWORK_SHARE).max(internet.max_per_ip);
        shared.per_network.set_limits(usize::MAX, share);
        let network = network_of(ip);
        let slot = shared.per_network.take(network);
        Some(slot.map_err(|_| format!("{share} connections open from the network of {network}"))?)
    } else {
        None
    };
    let ip = limit_key(ip);
    let mut map = moqui_lib::sync::lock(per_ip);
    let now = Instant::now();
    // forget the addresses with nothing open, no connection in the last minute and no mail in the last hour, so the map
    // stays small
    if map.len() > 10_000 {
        map.retain(|_, entry| {
            entry
                .recent
                .retain(|at| now.duration_since(*at) < Duration::from_secs(60));
            entry.hour.expire(now);
            entry.open > 0 || !entry.recent.is_empty() || !entry.hour.is_empty()
        });
    }
    let entry = map.entry(ip).or_default();
    entry
        .recent
        .retain(|at| now.duration_since(*at) < Duration::from_secs(60));
    if entry.open >= internet.max_per_ip {
        return Err(format!("{} connections open (max-connections-per-ip)", entry.open));
    }
    if entry.recent.len() >= internet.per_minute {
        return Err(format!(
            "{} connections in the last minute (connections-per-minute)",
            entry.recent.len()
        ));
    }
    entry.open += 1;
    entry.recent.push_back(now);
    Ok(IpSlot {
        _network: network,
        per_ip,
        ip,
    })
}

/// Why a message of `size` bytes from `ip` (by its [`limit_key`]) and from the envelope sender `mail_from` would go
/// past the internet mode's hourly limits, whichever is reached first, or none (SEC-MAIL-07). At `MAIL` nothing tells
/// yet whether the client may send as that address, so its own allowance is asked; [`unproven_refusal`] asks for the
/// other mail that names it once SPF is checked.
fn hourly_refusal(
    per_ip: &std::sync::Mutex<std::collections::HashMap<IpAddr, PerIp>>,
    per_sender: &std::sync::Mutex<std::collections::HashMap<String, Hourly>>,
    internet: &Internet,
    ip: IpAddr,
    mail_from: &str,
    size: u64,
) -> Option<String> {
    let now = Instant::now();
    let ip = limit_key(ip);
    let by_ip = moqui_lib::sync::lock(per_ip)
        .get_mut(&ip)
        .and_then(|entry| entry.hour.over(now, internet, size));
    if let Some(why) = by_ip {
        return Some(format!("{ip}: {why}"));
    }
    sender_refusal(per_sender, internet, &sender_key(mail_from, None)?, now, size)
}

/// As [`hourly_refusal`], for a message SPF did not pass for: the allowance of its sender from the client's network.
fn unproven_refusal(
    per_sender: &std::sync::Mutex<std::collections::HashMap<String, Hourly>>,
    internet: &Internet,
    ip: IpAddr,
    mail_from: &str,
    size: u64,
) -> Option<String> {
    let key = sender_key(mail_from, Some(ip))?;
    sender_refusal(per_sender, internet, &key, Instant::now(), size)
}

fn sender_refusal(
    per_sender: &std::sync::Mutex<std::collections::HashMap<String, Hourly>>,
    internet: &Internet,
    key: &str,
    now: Instant,
    size: u64,
) -> Option<String> {
    let by_sender = moqui_lib::sync::lock(per_sender)
        .get_mut(key)
        .and_then(|hour| hour.over(now, internet, size));
    by_sender.map(|why| format!("<{}>: {why}", clip(key)))
}

/// Count a message of `size` bytes against its client address, whatever it is answered: it was read, and is checked.
fn charge_address(per_ip: &std::sync::Mutex<std::collections::HashMap<IpAddr, PerIp>>, ip: IpAddr, size: u64) {
    moqui_lib::sync::lock(per_ip)
        .entry(limit_key(ip))
        .or_default()
        .hour
        .charge(Instant::now(), size);
}

/// Count a stored message of `size` bytes against its envelope sender (`proven` when SPF passed for it, [`sender_key`]):
/// once, however many recipients it had.
fn charge_sender(
    per_sender: &std::sync::Mutex<std::collections::HashMap<String, Hourly>>,
    ip: IpAddr,
    mail_from: &str,
    proven: bool,
    size: u64,
) {
    let now = Instant::now();
    let Some(key) = sender_key(mail_from, (!proven).then_some(ip)) else {
        return;
    };
    let mut map = moqui_lib::sync::lock(per_sender);
    // forget the senders with no mail in the last hour, so the map stays small
    if map.len() > 10_000 {
        map.retain(|_, hour| {
            hour.expire(now);
            !hour.is_empty()
        });
    }
    map.entry(key).or_default().charge(now, size);
}

/// A place among `smtp-server` `max-connections`, given back on drop.
struct Slot<'a>(&'a AtomicUsize);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// What takes a connection that came down an edge member's front link ([`serve_tunneled`]).
type Tunneled = Arc<dyn Fn(Box<dyn Io>, SocketAddr) -> bool + Send + Sync>;

/// The running listener's [`Tunneled`], kept on the factory.
#[derive(Default)]
struct SmtpTunnels(std::sync::Mutex<Option<Tunneled>>);

/// Whether the SMTP listener of `factory`'s server runs, so a front's SMTP tunnel can go to it.
#[cfg_attr(not(feature = "edge"), allow(dead_code))]
pub(crate) fn takes_tunnels(factory: &ExecutionContextFactory) -> bool {
    moqui_lib::sync::lock(&factory.extension(|_| SmtpTunnels::default()).0).is_some()
}

/// Serve `stream`, a connection a front node's SMTP port sent down this node's own front link (plans/archive/Edge-Node2.md
/// §4.7), on the running listener: it starts with a PROXY v1 or v2 header naming the client, which is believed because
/// it came over that link, and its address must be allowed as a direct client's would. `front` is the client the
/// front named for the tunnel, kept while the header names none. False when no listener runs.
#[cfg_attr(not(feature = "edge"), allow(dead_code))]
pub(crate) fn serve_tunneled(factory: &ExecutionContextFactory, stream: Box<dyn Io>, front: SocketAddr) -> bool {
    let taker = moqui_lib::sync::lock(&factory.extension(|_| SmtpTunnels::default()).0).clone();
    taker.is_some_and(|taker| taker(stream, front))
}

/// The listener's state, shared by its connections; `config` is what each new session takes.
fn shared<B: Backend>(config: Arc<ArcSwap<SmtpConfig>>, tls: Option<TlsAcceptor>, backend: B) -> Arc<Shared<B>> {
    Arc::new(Shared {
        config,
        tls,
        backend,
        active: AtomicUsize::new(0),
        sessions: AtomicU64::new(0),
        per_ip: std::sync::Mutex::new(std::collections::HashMap::new()),
        per_network: moqui_lib::source_guard::SourceSlots::new(usize::MAX, 0),
        per_sender: std::sync::Mutex::new(std::collections::HashMap::new()),
    })
}

#[cfg(test)]
impl Stops {
    /// One signal for the loop and its sessions, as a test stops its listener.
    fn on(shutdown: watch::Receiver<bool>) -> Self {
        Self {
            accept: shutdown.clone(),
            sessions: shutdown,
            held: Arc::new(Held::default()),
        }
    }
}

/// The tunnel taker of the listener on `shared` until its accept stop: each connection served as one that came over a
/// front link, its PROXY header read, and told 421 with the listener's sessions.
fn tunnel_taker<B: Backend>(shared: &Arc<Shared<B>>, stops: &Stops) -> Tunneled {
    let (shared, accept, sessions, held) = (
        Arc::clone(shared),
        stops.accept.clone(),
        stops.sessions.clone(),
        Arc::clone(&stops.held),
    );
    Arc::new(move |stream: Box<dyn Io>, front: SocketAddr| {
        if *accept.borrow() {
            return false;
        }
        let (shared, sessions, hold) = (Arc::clone(&shared), sessions.clone(), held.hold_connection());
        tokio::spawn(async move {
            let _hold = hold;
            connection(stream, front, &shared, sessions, Via::FrontLink).await;
        });
        true
    })
}

/// Run the listener on `shared`, and keep its tunnel taker on `factory`.
fn run<B: Backend>(
    factory: &Arc<ExecutionContextFactory>,
    listener: TcpListener,
    shared: Arc<Shared<B>>,
    stops: Stops,
) {
    *moqui_lib::sync::lock(&factory.extension(|_| SmtpTunnels::default()).0) = Some(tunnel_taker(&shared, &stops));
    // counted from now, so a stop begun before the loop's first poll waits for it
    let looping = stops.held.hold_loop();
    crate::edge::handle().spawn(accept_loop(listener, shared, stops, looping));
}

/// Accept connections until `shutdown` says stop. `tls` is there when STARTTLS is on.
#[cfg(test)]
pub(crate) async fn serve<B: Backend>(
    listener: TcpListener,
    config: SmtpConfig,
    tls: Option<TlsAcceptor>,
    backend: B,
    shutdown: watch::Receiver<bool>,
) {
    let stops = Stops::on(shutdown);
    let looping = stops.held.hold_loop();
    let config = Arc::new(ArcSwap::from_pointee(config));
    accept_loop(listener, shared(config, tls, backend), stops, looping).await;
}

/// How a connection reached the listener.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Via {
    /// Its own port: a PROXY header is read only with `proxy-protocol` on.
    Listener,
    /// Down this node's own front link from a front node's SMTP port (plans/archive/Edge-Node2.md §4.7): its PROXY header names
    /// the client.
    FrontLink,
}

/// Accept until the accept stop, then let the port go before `looping` says the loop has ended. Each session it takes
/// is told 421 at the sessions' stop and counted until it ends.
async fn accept_loop<B: Backend>(
    listener: TcpListener,
    shared: Arc<Shared<B>>,
    stops: Stops,
    looping: crate::held::HeldGuard,
) {
    let Stops {
        accept: mut stopped,
        sessions,
        held,
    } = stops;
    let address = listener.local_addr().ok();
    loop {
        tokio::select! {
            changed = stopped.changed() => {
                if changed.is_err() || *stopped.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => {
                    let _ = stream.set_nodelay(true);
                    let (shared, sessions, hold) = (Arc::clone(&shared), sessions.clone(), held.hold_connection());
                    tokio::spawn(async move {
                        let _hold = hold;
                        connection(Box::new(stream), peer, &shared, sessions, Via::Listener).await;
                    });
                }
                Err(err) => {
                    tracing::warn!("SMTP accept failed: {err}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        }
    }
    drop(listener);
    drop(looping);
    match address {
        Some(address) => tracing::info!("SMTP listener on {address} stopped"),
        None => tracing::info!("SMTP listener stopped"),
    }
}

fn session_id(shared: &Shared<impl Backend>) -> String {
    let number = shared.sessions.fetch_add(1, Ordering::Relaxed);
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    format!("{seconds:X}{:04X}", number & 0xFFFF)
}

async fn connection<B: Backend>(
    mut stream: Box<dyn Io>,
    peer: SocketAddr,
    shared: &Shared<B>,
    shutdown: watch::Receiver<bool>,
    via: Via,
) {
    let id = session_id(shared);
    let peer_ip = peer.ip().to_canonical();
    // the session keeps the settings it started with; a change applies to the next one
    let config = shared.config.load_full();
    // from a front link, the client is the one its PROXY header names, checked once it is read (Session::session)
    let proxied = config.proxy_protocol || via == Via::FrontLink;
    if via == Via::Listener && !config.takes_peer(peer_ip) {
        tracing::warn!(
            "SMTP connection {id} from {peer_ip} refused: not in {}",
            if config.proxy_protocol {
                "smtp-server@proxy-addresses (or allowed-addresses, while that is empty)"
            } else {
                "smtp-server@allowed-addresses"
            }
        );
        let _ = reply_now(
            &mut stream,
            config.command_timeout,
            &format!("554 5.7.1 {} does not take mail from this address", config.hostname),
        )
        .await;
        let _ = stream.shutdown().await;
        return;
    }
    if shared.active.fetch_add(1, Ordering::SeqCst) >= config.max_connections {
        shared.active.fetch_sub(1, Ordering::SeqCst);
        tracing::warn!("SMTP connection {id} from {peer_ip} refused: smtp-server max-connections are open");
        let _ = reply_now(
            &mut stream,
            config.command_timeout,
            "421 4.7.0 Too many connections, try again later",
        )
        .await;
        let _ = stream.shutdown().await;
        return;
    }
    let _slot = Slot(&shared.active);
    // behind PROXY the limits count the client the header names, once it is read (Session::session)
    let _ip_slot = match config.internet.as_ref().filter(|_| !proxied) {
        Some(internet) => match take_ip_slot(shared, &config, internet, peer_ip) {
            Ok(slot) => Some(slot),
            Err(why) => {
                tracing::warn!("SMTP connection {id} from {peer_ip} refused: {why}");
                let _ = reply_now(
                    &mut stream,
                    config.command_timeout,
                    "421 4.7.0 Too many connections from your address, try again later",
                )
                .await;
                let _ = stream.shutdown().await;
                return;
            }
        },
        None => None,
    };
    let started = Instant::now();
    let mut session = Session {
        shared,
        config: Arc::clone(&config),
        id,
        client_ip: peer_ip,
        stream: BufReader::new(stream),
        shutdown,
        deadline: started + config.session_timeout,
        helo: None,
        esmtp: false,
        tls: false,
        transaction: None,
        errors: 0,
        messages: 0,
        message_bytes: 0,
        accepted: 0,
        refused: 0,
        ip_slot: None,
        proxied,
        idle_since: Some(started),
    };
    let end = session.run().await;
    let _ = session.stream.get_mut().shutdown().await;
    let level_error = matches!(end, End::Io(_) | End::Tls(_) | End::Pipelining);
    let text = format!(
        "{} session {} from {}{} ({}{}): {} messages, {} recipients accepted, {} refused, {} in {}ms",
        if config.lmtp { "LMTP" } else { "SMTP" },
        session.id,
        session.client_ip,
        if session.client_ip == peer_ip {
            String::new()
        } else {
            format!(" through {peer_ip}")
        },
        session.helo.as_deref().unwrap_or("no EHLO"),
        if session.tls { ", TLS" } else { "" },
        session.messages,
        session.accepted,
        session.refused,
        end.text(),
        started.elapsed().as_millis()
    );
    if level_error {
        tracing::warn!("{text}");
    } else {
        tracing::info!("{text}");
    }
}

/// Write one reply now, within `wait`; several lines are joined with CRLF.
async fn reply_now<W: AsyncWrite + Unpin + ?Sized>(writer: &mut W, wait: Duration, line: &str) -> Result<(), End> {
    let mut bytes = Vec::with_capacity(line.len() + 2);
    bytes.extend_from_slice(line.as_bytes());
    bytes.extend_from_slice(b"\r\n");
    match tokio::time::timeout(wait, writer.write_all(&bytes)).await {
        Err(_) => Err(End::Timeout),
        Ok(Err(err)) => Err(End::Io(err.to_string())),
        Ok(Ok(())) => Ok(()),
    }
}

/// Why a session ended.
enum End {
    Quit,
    Closed,
    Timeout,
    Shutdown,
    TooLong,
    TooManyErrors,
    /// In internet mode, past the messages or bytes one connection may bring.
    TooManyMessages,
    /// Bytes after STARTTLS, before the handshake.
    Pipelining,
    Tls(String),
    Proxy(String),
    Io(String),
}

impl End {
    fn text(&self) -> String {
        match self {
            Self::Quit => "quit".to_string(),
            Self::Closed => "closed by the client".to_string(),
            Self::Timeout => "timed out".to_string(),
            Self::Shutdown => "server stopping".to_string(),
            Self::TooLong => "line too long".to_string(),
            Self::TooManyErrors => "too many errors".to_string(),
            Self::TooManyMessages => "too many messages on one connection".to_string(),
            Self::Pipelining => "refused: commands pipelined after STARTTLS".to_string(),
            Self::Tls(text) => format!("TLS handshake failed: {text}"),
            Self::Proxy(text) => format!("refused: {text}"),
            Self::Io(text) => format!("connection error: {text}"),
        }
    }
}

/// A mail transaction, from `MAIL FROM`.
struct Transaction {
    mail_from: String,
    utf8: bool,
    /// The DSN `RET` and `ENVID` (decoded), empty for none.
    ret: String,
    envid: String,
    /// Each accepted `RCPT TO`.
    recipients: Vec<Rcpt>,
    /// The `BDAT` chunks so far; `Some` from the first, so `DATA` is refused after it.
    chunks: Option<Vec<u8>>,
    /// A chunk went over `max-message-size`: the others are read and dropped, and the last is answered 552.
    too_big: bool,
}

/// An accepted recipient.
struct Rcpt {
    address: String,
    /// The account it goes to.
    account: String,
    dsn: Option<RecipientDsn>,
}

struct Session<'a, B> {
    shared: &'a Shared<B>,
    /// The listener's settings as this session started.
    config: Arc<SmtpConfig>,
    id: String,
    client_ip: IpAddr,
    /// The connection, which STARTTLS replaces with its TLS stream.
    stream: BufReader<Box<dyn Io>>,
    shutdown: tokio::sync::watch::Receiver<bool>,
    deadline: Instant,
    helo: Option<String>,
    esmtp: bool,
    tls: bool,
    transaction: Option<Transaction>,
    errors: usize,
    messages: usize,
    /// The bytes of the messages brought on this connection, stored or refused.
    message_bytes: usize,
    accepted: usize,
    refused: usize,
    /// In internet mode behind PROXY, the place of the client the header named among its address's connections.
    ip_slot: Option<IpSlot<'a>>,
    /// It starts with a PROXY header: `proxy-protocol` is on, or it came down a front link.
    proxied: bool,
    /// Since when the connection waits for the first accepted recipient of a message ([`INTERNET_IDLE`]); none once it
    /// has one, until that message ends.
    idle_since: Option<Instant>,
}

impl<B: Backend> Session<'_, B> {
    fn config(&self) -> &SmtpConfig {
        &self.config
    }

    /// The time left for one read: the command timeout, within the session's and, in internet mode while no recipient is
    /// accepted, within [`INTERNET_IDLE`].
    fn wait(&self) -> Result<Duration, End> {
        let mut deadline = self.deadline;
        if let Some(since) = self.idle_since.filter(|_| self.config().internet.is_some()) {
            deadline = deadline.min(since + INTERNET_IDLE);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(End::Timeout);
        }
        Ok(left.min(self.config().command_timeout))
    }

    async fn reply(&mut self, line: &str) -> Result<(), End> {
        let wait = self.wait()?;
        reply_now(self.stream.get_mut(), wait, line).await
    }

    /// The transaction ends, and the connection waits for its next message's recipient from now if it had one.
    fn end_transaction(&mut self) {
        self.transaction = None;
        self.idle_since.get_or_insert_with(Instant::now);
    }

    /// A reply that counts as an error; too many of them close the connection.
    async fn error(&mut self, line: &str) -> Result<(), End> {
        self.errors += 1;
        if self.errors >= MAX_ERRORS {
            self.reply("421 4.7.0 Too many errors, closing the connection").await?;
            return Err(End::TooManyErrors);
        }
        self.reply(line).await
    }

    /// Read up to and with the next LF, at most `limit` bytes, into `buf`.
    async fn read_line(&mut self, limit: usize, buf: &mut Vec<u8>) -> Result<(), End> {
        buf.clear();
        let wait = self.wait()?;
        let mut limited = (&mut self.stream).take(limit as u64);
        let read = limited.read_until(b'\n', buf);
        tokio::select! {
            changed = self.shutdown.changed() => {
                let _ = changed;
                Err(End::Shutdown)
            }
            result = tokio::time::timeout(wait, read) => match result {
                Err(_) => Err(End::Timeout),
                Ok(Err(err)) => Err(End::Io(err.to_string())),
                Ok(Ok(0)) => Err(End::Closed),
                Ok(Ok(_)) => Ok(()),
            }
        }
    }

    async fn read_exact(&mut self, buf: &mut [u8]) -> Result<(), End> {
        let wait = self.wait()?;
        match tokio::time::timeout(wait, self.stream.read_exact(buf)).await {
            Err(_) => Err(End::Timeout),
            Ok(Err(err)) if err.kind() == std::io::ErrorKind::UnexpectedEof => Err(End::Closed),
            Ok(Err(err)) => Err(End::Io(err.to_string())),
            Ok(Ok(_)) => Ok(()),
        }
    }

    async fn run(&mut self) -> End {
        match self.session().await {
            Ok(()) => End::Quit,
            Err(End::Timeout) => {
                let _ = reply_now(
                    self.stream.get_mut(),
                    Duration::from_secs(5),
                    "421 4.4.2 Timeout, closing the connection",
                )
                .await;
                End::Timeout
            }
            Err(End::Shutdown) => {
                let _ = reply_now(
                    self.stream.get_mut(),
                    Duration::from_secs(5),
                    "421 4.3.2 Server stopping, try again later",
                )
                .await;
                End::Shutdown
            }
            Err(end) => end,
        }
    }

    async fn session(&mut self) -> Result<(), End> {
        if self.proxied {
            let source = self.read_proxy().await?;
            if let Some(source) = source {
                let source = source.to_canonical();
                if !self.config().allows(source) {
                    let _ = self
                        .reply(&format!(
                            "554 5.7.1 {} does not take mail from this address",
                            self.config().hostname
                        ))
                        .await;
                    return Err(End::Proxy(format!("{source} is not in smtp-server@allowed-addresses")));
                }
                self.client_ip = source;
            } else if !self.config().allows(self.client_ip) {
                // LOCAL or UNSPEC: the client is the connection's own (from a front link, the one the front named)
                let _ = self
                    .reply(&format!(
                        "554 5.7.1 {} does not take mail from this address",
                        self.config().hostname
                    ))
                    .await;
                return Err(End::Proxy(format!(
                    "{} is not in smtp-server@allowed-addresses",
                    self.client_ip
                )));
            }
            if let Some(internet) = self.config().internet.as_ref() {
                match take_ip_slot(self.shared, self.config(), internet, self.client_ip) {
                    Ok(slot) => self.ip_slot = Some(slot),
                    Err(why) => {
                        let _ = self
                            .reply("421 4.7.0 Too many connections from your address, try again later")
                            .await;
                        return Err(End::Proxy(format!("{} refused: {why}", self.client_ip)));
                    }
                }
            }
        }
        let lmtp = self.config().lmtp;
        let greeting = format!(
            "220 {} {} mr-moqui",
            self.config().hostname,
            if lmtp { "LMTP" } else { "ESMTP" }
        );
        self.reply(&greeting).await?;
        let chunking = self.config().chunking;
        let starttls = self.shared.tls.is_some();
        let mut buf = Vec::with_capacity(512);
        loop {
            self.read_line(MAX_COMMAND, &mut buf).await?;
            if !buf.ends_with(b"\n") {
                self.reply("500 5.5.2 Line too long").await?;
                return Err(End::TooLong);
            }
            let line = String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string();
            let (verb, rest) = match line.split_once(' ') {
                Some((verb, rest)) => (verb.to_ascii_uppercase(), rest.trim().to_string()),
                None => (line.trim().to_ascii_uppercase(), String::new()),
            };
            match verb.as_str() {
                "EHLO" | "HELO" if !lmtp => self.hello(&verb, &rest).await?,
                "LHLO" if lmtp => self.hello(&verb, &rest).await?,
                "EHLO" | "HELO" => self.error("500 5.5.1 This is an LMTP server: use LHLO").await?,
                "MAIL" => self.mail(&rest).await?,
                "RCPT" => self.rcpt(&rest).await?,
                "DATA" => self.data(&rest).await?,
                "BDAT" if chunking => self.bdat(&rest).await?,
                "STARTTLS" if starttls => self.starttls(&rest).await?,
                "RSET" => {
                    self.end_transaction();
                    self.reply("250 2.0.0 Ok").await?;
                }
                "NOOP" => self.reply("250 2.0.0 Ok").await?,
                "QUIT" => {
                    self.reply("221 2.0.0 Bye").await?;
                    return Ok(());
                }
                "VRFY" => self.reply("252 2.5.0 Cannot VRFY user").await?,
                "HELP" => self.reply("214 2.0.0 See RFC 5321").await?,
                "STARTTLS" | "AUTH" | "BDAT" | "EXPN" | "ETRN" | "TURN" | "ATRN" => {
                    self.error("502 5.5.1 Command not implemented").await?;
                }
                _ => self.error("500 5.5.2 Command not recognized").await?,
            }
        }
    }

    /// The PROXY v1 or v2 header: the client's address, or none for a proxy's own connection (LOCAL, UNKNOWN).
    async fn read_proxy(&mut self) -> Result<Option<IpAddr>, End> {
        let wait = self.wait()?;
        match tokio::time::timeout(wait, crate::proxy_header::read(&mut self.stream)).await {
            Err(_) => Err(End::Timeout),
            Ok(Ok(source)) => Ok(source.map(|source| source.ip())),
            Ok(Err(ProxyError::Closed)) => Err(End::Closed),
            Ok(Err(ProxyError::Io(text))) => Err(End::Io(text)),
            Ok(Err(ProxyError::Invalid(text))) => Err(End::Proxy(text)),
        }
    }

    async fn hello(&mut self, verb: &str, rest: &str) -> Result<(), End> {
        let name = rest.split_whitespace().next().unwrap_or_default();
        if name.is_empty() {
            return self.error(&format!("501 5.5.4 Syntax: {verb} hostname")).await;
        }
        self.helo = Some(name.chars().take(255).collect());
        self.esmtp = verb != "HELO";
        self.end_transaction();
        let hostname = self.config().hostname.clone();
        if !self.esmtp {
            return self.reply(&format!("250 {hostname}")).await;
        }
        let size = self.config().max_message;
        let mut lines = vec![
            format!("250-{hostname}"),
            "250-PIPELINING".to_string(),
            format!("250-SIZE {size}"),
            "250-8BITMIME".to_string(),
            "250-SMTPUTF8".to_string(),
        ];
        if self.shared.tls.is_some() && !self.tls {
            lines.push("250-STARTTLS".to_string());
        }
        if self.config().chunking {
            lines.push("250-CHUNKING".to_string());
        }
        if self.config().dsn {
            lines.push("250-DSN".to_string());
        }
        lines.push("250 ENHANCEDSTATUSCODES".to_string());
        self.reply(&lines.join("\r\n")).await
    }

    /// STARTTLS: refuse bytes the client sent after it (they would be read as commands after the handshake, from
    /// before it: CVE-2011-0411), shake hands, and start the session over on the TLS stream.
    async fn starttls(&mut self, rest: &str) -> Result<(), End> {
        if !rest.is_empty() {
            return self.error("501 5.5.4 Syntax: STARTTLS").await;
        }
        if self.tls {
            return self.error("503 5.5.1 TLS already active").await;
        }
        let Some(acceptor) = self.shared.tls.clone() else {
            return self.error("502 5.5.1 Command not implemented").await;
        };
        if !self.stream.buffer().is_empty() {
            self.reply("554 5.5.0 Commands pipelined after STARTTLS, closing the connection")
                .await?;
            return Err(End::Pipelining);
        }
        self.reply("220 2.0.0 Ready to start TLS").await?;
        let wait = self.wait()?;
        let placeholder: Box<dyn Io> = Box::new(tokio::io::duplex(1).0);
        let plain = std::mem::replace(&mut self.stream, BufReader::new(placeholder)).into_inner();
        match tokio::time::timeout(wait, acceptor.accept(plain)).await {
            Err(_) => return Err(End::Tls("timed out".to_string())),
            Ok(Err(err)) => return Err(End::Tls(err.to_string())),
            Ok(Ok(secured)) => self.stream = BufReader::new(Box::new(secured)),
        }
        self.tls = true;
        self.helo = None;
        self.esmtp = false;
        self.end_transaction();
        Ok(())
    }

    async fn mail(&mut self, rest: &str) -> Result<(), End> {
        if self.helo.is_none() {
            let hello = if self.config().lmtp { "LHLO" } else { "EHLO" };
            return self.error(&format!("503 5.5.1 Send {hello} first")).await;
        }
        // only where STARTTLS is offered: a bind kept after a certificate did not load offers none, and a 530 there
        // would refuse all mail for good
        if self.config().require_tls && self.shared.tls.is_some() && !self.tls {
            return self.error("530 5.7.0 Must issue a STARTTLS command first").await;
        }
        if self.transaction.is_some() {
            return self.error("503 5.5.1 Nested MAIL command").await;
        }
        // a peer on the internet brings so many messages a connection, then connects again (SEC-MAIL-07)
        if let Some(internet) = self.config().internet.as_ref() {
            if self.messages >= internet.max_messages || self.message_bytes >= internet.max_bytes {
                self.reply("421 4.7.0 Too many messages on this connection, connect again")
                    .await?;
                return Err(End::TooManyMessages);
            }
        }
        let Some(path) = strip_keyword(rest, "FROM:") else {
            return self.error("501 5.5.4 Syntax: MAIL FROM:<address>").await;
        };
        let Some((address, parameters)) = parse_path(path) else {
            return self.error("501 5.1.7 Bad sender address syntax").await;
        };
        if too_long(&address) {
            return self.error("501 5.1.7 Sender address too long").await;
        }
        let dsn = self.esmtp && self.config().dsn;
        let mut utf8 = false;
        let mut ret = String::new();
        let mut envid = String::new();
        let mut declared_size = 0u64;
        let mut seen: Vec<String> = Vec::new();
        for parameter in parameters.split_whitespace() {
            let (key, value) = parameter.split_once('=').unwrap_or((parameter, ""));
            let key = key.to_ascii_uppercase();
            if seen.contains(&key) {
                return self.error(&format!("501 5.5.4 Duplicate {key} parameter")).await;
            }
            seen.push(key.clone());
            match key.as_str() {
                "SIZE" if self.esmtp => {
                    let Ok(size) = value.parse::<u64>() else {
                        return self.error("501 5.5.4 Bad SIZE parameter").await;
                    };
                    if size > self.config().max_message as u64 {
                        return self
                            .error("552 5.3.4 Message size exceeds fixed maximum message size")
                            .await;
                    }
                    declared_size = size;
                }
                "BODY" if self.esmtp && matches!(value.to_ascii_uppercase().as_str(), "7BIT" | "8BITMIME") => {}
                "SMTPUTF8" if self.esmtp && value.is_empty() => utf8 = true,
                "RET" if dsn => match value.to_ascii_uppercase().as_str() {
                    word @ ("FULL" | "HDRS") => ret = word.to_string(),
                    _ => return self.error("501 5.5.4 Bad RET parameter").await,
                },
                "ENVID" if dsn => match xtext(value, false).filter(|text| !text.is_empty() && value.len() <= 100) {
                    Some(text) => envid = text,
                    None => return self.error("501 5.5.4 Bad ENVID parameter").await,
                },
                _ => {
                    return self
                        .error(&format!("555 5.5.4 Unsupported option: {}", clip(parameter)))
                        .await
                }
            }
        }
        // the mail of the last hour from this client address and from this sender, whichever is reached first
        // (SEC-MAIL-07): a peer, or many peers sending as one address, waits and tries again
        let over_hour = self.config().internet.as_ref().and_then(|internet| {
            hourly_refusal(
                &self.shared.per_ip,
                &self.shared.per_sender,
                internet,
                self.client_ip,
                &address,
                declared_size,
            )
        });
        if let Some(why) = over_hour {
            tracing::warn!(
                "SMTP session {} answered MAIL FROM <{}> with 451: {why}",
                self.id,
                clip(&address)
            );
            return self.reply(OVER_HOUR).await;
        }
        self.transaction = Some(Transaction {
            mail_from: address,
            utf8,
            ret,
            envid,
            recipients: Vec::new(),
            chunks: None,
            too_big: false,
        });
        self.reply("250 2.1.0 Ok").await
    }

    /// Whether Rspamd is asked here and one more recipient, `address`, is past what it is told ([`RSPAMD_RECIPIENTS`]).
    fn past_rspamd(&self, address: &str) -> bool {
        let asked = self
            .config()
            .internet
            .as_ref()
            .is_some_and(|internet| !internet.rspamd_url.is_empty());
        let header = |address: &str| "Rcpt: \r\n".len() + address.len();
        let named = self.transaction.iter().flat_map(|transaction| &transaction.recipients);
        asked && named.map(|rcpt| header(&rcpt.address)).sum::<usize>() + header(address) > RSPAMD_RECIPIENTS
    }

    async fn rcpt(&mut self, rest: &str) -> Result<(), End> {
        let Some(count) = self
            .transaction
            .as_ref()
            .map(|transaction| transaction.recipients.len())
        else {
            return self.error("503 5.5.1 Need MAIL command").await;
        };
        let Some(path) = strip_keyword(rest, "TO:") else {
            return self.error("501 5.5.4 Syntax: RCPT TO:<address>").await;
        };
        let Some((address, parameters)) = parse_path(path) else {
            return self.error("501 5.1.3 Bad recipient address syntax").await;
        };
        if too_long(&address) {
            return self.error("501 5.1.3 Recipient address too long").await;
        }
        let dsn_on = self.esmtp && self.config().dsn;
        let mut dsn = RecipientDsn::default();
        let mut seen: Vec<String> = Vec::new();
        for parameter in parameters.split_whitespace() {
            let (key, value) = parameter.split_once('=').unwrap_or((parameter, ""));
            let key = key.to_ascii_uppercase();
            if seen.contains(&key) {
                return self.error(&format!("501 5.5.4 Duplicate {key} parameter")).await;
            }
            seen.push(key.clone());
            match key.as_str() {
                "NOTIFY" if dsn_on => match parse_notify(value) {
                    Some(notify) => dsn.notify = notify,
                    None => return self.error("501 5.5.4 Bad NOTIFY parameter").await,
                },
                "ORCPT" if dsn_on => match parse_orcpt(value) {
                    Some(original) => dsn.original = original,
                    None => return self.error("501 5.5.4 Bad ORCPT parameter").await,
                },
                _ => {
                    return self
                        .error(&format!("555 5.5.4 Unsupported option: {}", clip(parameter)))
                        .await
                }
            }
        }
        let well_formed = address
            .rsplit_once('@')
            .is_some_and(|(local, domain)| !local.is_empty() && !domain.is_empty());
        if !well_formed && !address.eq_ignore_ascii_case("postmaster") {
            return self.error("501 5.1.3 Bad recipient address syntax").await;
        }
        if count >= self.config().max_recipients || self.past_rspamd(&address) {
            self.refused += 1;
            return self.reply("452 4.5.3 Too many recipients").await;
        }
        let answer = if well_formed {
            let delimiters = self.config().plus_separator.clone();
            self.shared.backend.recipient(address.clone(), delimiters).await
        } else {
            RcptAnswer::Unknown
        };
        match answer {
            RcptAnswer::Local(account) => {
                let dsn = (!seen.is_empty()).then(|| RecipientDsn {
                    address: address.clone(),
                    ..dsn
                });
                if let Some(transaction) = self.transaction.as_mut() {
                    transaction.recipients.push(Rcpt { address, account, dsn });
                }
                self.accepted += 1;
                self.idle_since = None;
                self.reply("250 2.1.5 Ok").await
            }
            RcptAnswer::Unknown => {
                self.refused += 1;
                tracing::info!(
                    "SMTP session {} refused recipient {}: no hosted or shared account has it",
                    self.id,
                    clip(&address)
                );
                let line = format!(
                    "550 5.1.1 <{}>: Recipient address rejected: User unknown",
                    clip(&address)
                );
                // in internet mode each counts as an error, so one connection cannot try local addresses without end
                // (SEC-MAIL-07)
                if self.config().internet.is_some() {
                    return self.error(&line).await;
                }
                self.reply(&line).await
            }
            RcptAnswer::OverQuota => {
                // not an error: the sender keeps the mail and tries again once the owner has made room
                self.refused += 1;
                tracing::info!(
                    "SMTP session {} answered recipient {} with 452: its account is over its mailbox quota",
                    self.id,
                    clip(&address)
                );
                self.reply(&format!(
                    "452 4.2.2 <{}>: Mailbox full, try again later",
                    clip(&address)
                ))
                .await
            }
            RcptAnswer::QueueFull => {
                self.refused += 1;
                tracing::info!(
                    "SMTP session {} answered recipient {} with 452: its node's queue is full for now",
                    self.id,
                    clip(&address)
                );
                self.reply(&format!(
                    "452 4.3.1 <{}>: Insufficient system storage, try again later",
                    clip(&address)
                ))
                .await
            }
            RcptAnswer::TempFail(text) => {
                self.refused += 1;
                tracing::error!(
                    "SMTP session {} could not look up recipient {}: {text}",
                    self.id,
                    clip(&address)
                );
                self.reply(&format!(
                    "451 4.3.0 <{}>: Temporary lookup failure, try again later",
                    clip(&address)
                ))
                .await
            }
        }
    }

    async fn data(&mut self, rest: &str) -> Result<(), End> {
        if !rest.is_empty() {
            return self.error("501 5.5.4 Syntax: DATA").await;
        }
        let Some(transaction) = self.transaction.as_ref() else {
            return self.error("503 5.5.1 Need MAIL command").await;
        };
        if transaction.chunks.is_some() {
            return self.error("503 5.5.1 DATA after BDAT").await;
        }
        if transaction.recipients.is_empty() {
            return self.error("554 5.5.1 No valid recipients").await;
        }
        self.reply("354 End data with <CR><LF>.<CR><LF>").await?;
        let raw = self.read_data().await?;
        let Some(transaction) = self.transaction.take() else {
            return self.reply("503 5.5.1 Need MAIL command").await;
        };
        let answered = self.finish_message(transaction, raw).await;
        self.end_transaction();
        answered
    }

    /// `BDAT size [LAST]`: the chunk is read whatever the answer, so the next command is where the client expects.
    async fn bdat(&mut self, rest: &str) -> Result<(), End> {
        let mut words = rest.split_whitespace();
        let size = words
            .next()
            .filter(|word| word.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|word| word.parse::<u64>().ok());
        let last = match words.next() {
            None => Some(false),
            Some(word) if word.eq_ignore_ascii_case("LAST") => Some(true),
            Some(_) => None,
        };
        let (Some(size), Some(last), None) = (size, last, words.next()) else {
            return self.error("501 5.5.4 Syntax: BDAT size [LAST]").await;
        };
        let refusal = match self.transaction.as_ref() {
            None => Some("503 5.5.1 Need MAIL command"),
            Some(transaction) if transaction.recipients.is_empty() => Some("554 5.5.1 No valid recipients"),
            Some(_) => None,
        };
        self.read_chunk(size, refusal.is_none()).await?;
        if let Some(line) = refusal {
            return self.error(line).await;
        }
        if !last {
            return self.reply(&format!("250 2.0.0 {size} octets received")).await;
        }
        let Some(mut transaction) = self.transaction.take() else {
            return self.reply("503 5.5.1 Need MAIL command").await;
        };
        let raw = if transaction.too_big {
            None
        } else {
            Some(transaction.chunks.take().unwrap_or_default())
        };
        let answered = self.finish_message(transaction, raw).await;
        self.end_transaction();
        answered
    }

    /// Read a `BDAT` chunk of `size` bytes as it is, onto the transaction's when `keep` (dropped once over the limit).
    async fn read_chunk(&mut self, size: u64, keep: bool) -> Result<(), End> {
        let max = self.config().max_message;
        if keep {
            if let Some(transaction) = self.transaction.as_mut() {
                transaction.chunks.get_or_insert_with(Vec::new);
            }
        }
        let mut piece = vec![0_u8; usize::try_from(size).map_or(DATA_CHUNK, |size| size.min(DATA_CHUNK))];
        let mut left = size;
        while left > 0 {
            let length = usize::try_from(left).map_or(piece.len(), |left| left.min(piece.len()));
            self.read_exact(&mut piece[..length]).await?;
            left -= length as u64;
            let Some(transaction) = self.transaction.as_mut().filter(|_| keep) else {
                continue;
            };
            if transaction.too_big {
                continue;
            }
            let chunks = transaction.chunks.get_or_insert_with(Vec::new);
            if chunks.len() + length > max {
                transaction.too_big = true;
                transaction.chunks = Some(Vec::new());
            } else {
                chunks.extend_from_slice(&piece[..length]);
            }
        }
        Ok(())
    }

    /// One reply, or in LMTP the same reply for each recipient.
    async fn reply_all(&mut self, transaction: &Transaction, line: &str) -> Result<(), End> {
        if !self.config().lmtp {
            return self.reply(line).await;
        }
        let lines = vec![line; transaction.recipients.len().max(1)];
        self.reply(&lines.join("\r\n")).await
    }

    /// The end of `DATA` or the last `BDAT`: store the message (none when it was over the limit) and answer. It counts
    /// toward the connection's messages and, in internet mode, its address's hour, stored or not.
    async fn finish_message(&mut self, transaction: Transaction, raw: Option<Vec<u8>>) -> Result<(), End> {
        let read = raw.as_ref().map_or(self.config().max_message, Vec::len);
        self.messages += 1;
        self.message_bytes = self.message_bytes.saturating_add(read);
        if self.config().internet.is_some() {
            charge_address(&self.shared.per_ip, self.client_ip, read as u64);
        }
        let Some(raw) = raw else {
            tracing::warn!(
                "SMTP session {} refused a message from <{}>: larger than smtp-server max-message-size ({} bytes)",
                self.id,
                clip(&transaction.mail_from),
                self.config().max_message
            );
            return self
                .reply_all(
                    &transaction,
                    "552 5.3.4 Message size exceeds fixed maximum message size",
                )
                .await;
        };
        let size = raw.len();
        let mut grouped: Vec<Recipients> = Vec::new();
        for rcpt in &transaction.recipients {
            let group = match grouped.iter().position(|group| group.email_account_id == rcpt.account) {
                Some(at) => &mut grouped[at],
                None => {
                    grouped.push(Recipients {
                        email_account_id: rcpt.account.clone(),
                        ..Recipients::default()
                    });
                    let last = grouped.len() - 1;
                    &mut grouped[last]
                }
            };
            if !group.addresses.contains(&rcpt.address) {
                group.addresses.push(rcpt.address.clone());
            }
            if let Some(dsn) = &rcpt.dsn {
                if !group.dsn.iter().any(|seen| seen.address == dsn.address) {
                    group.dsn.push(dsn.clone());
                }
            }
        }
        let (raw, sender_proven) = match self.config().internet.clone() {
            Some(internet) => match self.check(&internet, &transaction, raw).await {
                Ok(checked) => checked,
                Err(reply) => return self.reply_all(&transaction, &reply).await,
            },
            None => (raw, false),
        };
        let protocol = received_protocol(self.config().lmtp, self.esmtp, transaction.utf8, self.tls);
        let message = Message {
            raw,
            envelope: Envelope {
                mail_from: transaction.mail_from.clone(),
                helo: self.helo.clone().unwrap_or_default(),
                client_ip: self.client_ip.to_string(),
                protocol,
                session_id: self.id.clone(),
                hostname: self.config().hostname.clone(),
                dsn_ret: transaction.ret.clone(),
                dsn_envid: transaction.envid.clone(),
            },
            recipients: grouped,
            delimiters: self.config().plus_separator.clone(),
            options: Options {
                spam_headers: self.config().spam_headers.clone(),
                authserv_id: self.config().authserv_id.clone(),
            },
        };
        let answer = self.shared.backend.deliver(message).await;
        let recipients = transaction
            .recipients
            .iter()
            .map(|rcpt| rcpt.address.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        match answer {
            DataAnswer::Stored { accounts, summary } => {
                let result = |account: &str| {
                    accounts
                        .iter()
                        .find(|(id, _)| id == account)
                        .map_or(AccountResult::Failed, |(_, result)| *result)
                };
                let failed: Vec<&str> = transaction
                    .recipients
                    .iter()
                    .filter(|rcpt| result(&rcpt.account) == AccountResult::Failed)
                    .map(|rcpt| rcpt.address.as_str())
                    .collect();
                let lmtp = self.config().lmtp;
                if !failed.is_empty() {
                    tracing::error!(
                        "SMTP session {} could not store a message of {size} bytes from <{}> for {}, answered 451{}: \
                         {summary}",
                        self.id,
                        clip(&transaction.mail_from),
                        failed.join(", "),
                        if lmtp { " for them" } else { "" }
                    );
                    if !lmtp {
                        return self.reply("451 4.3.0 Message not stored, try again later").await;
                    }
                }
                if failed.len() < transaction.recipients.len() {
                    if self.config().internet.is_some() {
                        charge_sender(
                            &self.shared.per_sender,
                            self.client_ip,
                            &transaction.mail_from,
                            sender_proven,
                            size as u64,
                        );
                    }
                    tracing::info!(
                        "SMTP session {} stored a message of {size} bytes from <{}> to {recipients}: {summary}",
                        self.id,
                        clip(&transaction.mail_from),
                    );
                }
                let stored_as = format!("{}.{}", self.id, self.messages);
                if !lmtp {
                    return self.reply(&format!("250 2.0.0 Ok: stored as {stored_as}")).await;
                }
                let lines: Vec<String> = transaction
                    .recipients
                    .iter()
                    .map(|rcpt| {
                        let address = clip(&rcpt.address);
                        match result(&rcpt.account) {
                            AccountResult::Stored => format!("250 2.1.5 <{address}> Ok: stored as {stored_as}"),
                            AccountResult::Gone => format!("550 5.1.1 <{address}>: Mailbox is gone"),
                            AccountResult::Failed => {
                                format!("451 4.3.0 <{address}>: Message not stored, try again later")
                            }
                        }
                    })
                    .collect();
                self.reply(&lines.join("\r\n")).await
            }
            DataAnswer::TempFail(text) => {
                tracing::error!(
                    "SMTP session {} could not store a message of {size} bytes from <{}> to {recipients}, answered \
                     451: {text}",
                    self.id,
                    clip(&transaction.mail_from),
                );
                self.reply_all(&transaction, "451 4.3.0 Message not stored, try again later")
                    .await
            }
            DataAnswer::Rejected(text) => {
                tracing::warn!(
                    "SMTP session {} refused a message of {size} bytes from <{}>: {text}",
                    self.id,
                    clip(&transaction.mail_from)
                );
                self.reply_all(&transaction, &format!("554 5.6.0 {}", clip(&text)))
                    .await
            }
        }
    }

    /// The internet mode's checks after the data, before the answer: SPF, DKIM, DMARC and ARC, and the Rspamd verdict.
    /// The message with this listener's `Authentication-Results` and spam verdict fields on top (any that came claiming
    /// its authserv-id, and any spam verdict fields, removed), or the reply refusing it: 550 for a DMARC failure under a
    /// reject policy or Rspamd's reject, 451 for Rspamd's soft reject or greylist. Quarantine and Rspamd's "add header"
    /// mark it as spam, so it goes to Junk. With the message, whether SPF passed for its envelope sender; one it did not
    /// pass for is answered 451 once its sender's allowance from that network is used ([`unproven_refusal`]).
    async fn check(
        &mut self,
        internet: &Internet,
        transaction: &Transaction,
        raw: Vec<u8>,
    ) -> Result<(Vec<u8>, bool), String> {
        let config = self.config();
        let session = moqui_mail::auth::Session {
            client_ip: Some(self.client_ip),
            helo: self.helo.clone().unwrap_or_default(),
            mail_from: transaction.mail_from.clone(),
            hostname: config.hostname.clone(),
        };
        let verdict = moqui_mail::auth::verify(
            raw.clone(),
            session.clone(),
            config.authserv_id.clone(),
            internet.records.clone(),
        )
        .await;
        tracing::info!(
            "SMTP session {} from {} <{}>: {}",
            self.id,
            self.client_ip,
            clip(&transaction.mail_from),
            verdict.summary
        );
        if verdict.temp_error {
            // the checks did not finish: the sender tries again rather than the message going in unjudged
            return Err("451 4.7.0 Temporary authentication failure, try again later".to_string());
        }
        if let Some(why) = &verdict.refused {
            // no single author domain for DMARC to judge (SEC-MAIL-81)
            return Err(format!("550 5.7.1 {why}"));
        }
        if verdict.dmarc == moqui_mail::auth::DmarcAction::Reject {
            return Err(format!(
                "550 5.7.1 Rejected by the DMARC policy of {}",
                clip(&verdict.domain)
            ));
        }
        if !verdict.sender_proven {
            let over = unproven_refusal(
                &self.shared.per_sender,
                internet,
                self.client_ip,
                &transaction.mail_from,
                raw.len() as u64,
            );
            if let Some(why) = over {
                tracing::warn!("SMTP session {} answered a message with 451: {why}", self.id);
                return Err(OVER_HOUR.to_string());
            }
        }
        let mut spam = verdict.dmarc == moqui_mail::auth::DmarcAction::Quarantine;
        let mut status = if spam {
            format!("Yes, DMARC quarantine of {}", clip(&verdict.domain))
        } else {
            "No".to_string()
        };
        if !internet.rspamd_url.is_empty() {
            let recipients: Vec<String> = transaction.recipients.iter().map(|rcpt| rcpt.address.clone()).collect();
            match rspamd(&internet.rspamd_url, &raw, &session, &self.id, &recipients).await {
                Ok(answer) => {
                    tracing::info!(
                        "SMTP session {}: Rspamd {} (score {} of {})",
                        self.id,
                        answer.action,
                        answer.score,
                        answer.required
                    );
                    match answer.action.as_str() {
                        "reject" => return Err("550 5.7.1 Rejected as spam".to_string()),
                        "soft reject" | "greylist" => return Err("451 4.7.1 Try again later".to_string()),
                        "add header" | "rewrite subject" => spam = true,
                        _ => {}
                    }
                    if !status.starts_with("Yes") {
                        status = format!(
                            "{}, score={} required={}",
                            if spam { "Yes" } else { "No" },
                            answer.score,
                            answer.required
                        );
                    }
                }
                // our own doing, and it passes: the sender tries again rather than the message going in unjudged
                Err(SendFailure::Limit(why)) => {
                    tracing::warn!(
                        "SMTP session {} answered a message with 451, Rspamd not asked: {why}",
                        self.id
                    );
                    return Err("451 4.3.0 Spam check not available, try again later".to_string());
                }
                Err(err) => tracing::warn!("SMTP session {}: no Rspamd verdict, taken as not spam: {err}", self.id),
            }
        }
        let mut fields = vec![verdict.field];
        for name in &internet.spam_fields {
            let value = if name.to_ascii_lowercase().ends_with("status") {
                status.clone()
            } else if spam {
                "YES".to_string()
            } else {
                "NO".to_string()
            };
            fields.push(format!("{name}: {value}\r\n"));
        }
        let raw = moqui_mail::auth::rewrite_head(&raw, &config.authserv_id, &internet.spam_fields, &fields);
        Ok((raw, verdict.sender_proven))
    }

    /// The message up to `CRLF.CRLF`, dot-unstuffed; none when it is larger than the limit (read to its end anyway).
    /// Only a `.` line after a CRLF ends it, so a bare LF cannot end the data early.
    async fn read_data(&mut self) -> Result<Option<Vec<u8>>, End> {
        let max = self.config().max_message;
        let mut out: Vec<u8> = Vec::new();
        let mut too_big = false;
        let mut line = Vec::with_capacity(1024);
        let mut line_start = true;
        loop {
            self.read_line(DATA_CHUNK, &mut line).await?;
            if line_start && line == b".\r\n" {
                break;
            }
            let content = match line.strip_prefix(b".") {
                Some(unstuffed) if line_start => unstuffed,
                _ => &line[..],
            };
            if !too_big {
                if out.len() + content.len() > max {
                    too_big = true;
                    out = Vec::new();
                } else {
                    out.extend_from_slice(content);
                }
            }
            line_start = line.ends_with(b"\r\n");
        }
        Ok((!too_big).then_some(out))
    }
}

/// Rspamd's answer (its `/checkv2` HTTP API).
struct Rspamd {
    action: String,
    score: f64,
    required: f64,
}

/// The client every Rspamd check shares, so a message does not pay for a new connection and TLS setup. Its guards are
/// the client's, not the call's, so one client keeps them all: a 20-second timeout, no redirect, no proxy named in the
/// environment (which would resolve the name past the resolver), and a resolver that leaves link-local and cloud
/// metadata addresses out of a name. An address written out in the URL is checked in [`rspamd`] at each call.
fn rspamd_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: std::sync::OnceLock<Result<reqwest::Client, String>> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .dns_resolver(std::sync::Arc::new(moqui_lib::http::NotLinkLocal))
                .build()
                .map_err(|err| err.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// A name or address the client gave as a header's value: whole, in UTF-8, as Rspamd reads it, without its control
/// characters, which no header holds. The check runs whatever the client called itself.
fn header_text(text: &str) -> reqwest::header::HeaderValue {
    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
    reqwest::header::HeaderValue::from_bytes(clean.as_bytes())
        .unwrap_or_else(|_| reqwest::header::HeaderValue::from_static(""))
}

/// Ask Rspamd at `url` about `raw` from `session` (its address, EHLO name, sender and this node's name), to
/// `recipients`, within 20 seconds; `queue_id` names it in Rspamd's log. The URL is the administrator's
/// (`smtp-server@rspamd-url`), so it may be this machine or the private network, as for any configured endpoint
/// (`moqui_lib::http::RestClient::deny_link_local_addresses`), but never a link-local or cloud metadata address: the
/// resolver leaves such addresses out of a name, an address written out is refused here, and no redirect or proxy is
/// followed.
async fn rspamd(
    url: &str,
    raw: &[u8],
    session: &moqui_mail::auth::Session,
    queue_id: &str,
    recipients: &[String],
) -> Result<Rspamd, SendFailure> {
    let endpoint = format!("{}/checkv2", url.trim_end_matches('/'));
    let parsed = reqwest::Url::parse(&endpoint).map_err(|err| format!("{url}: {err}"))?;
    if moqui_lib::http::link_local_literal(&parsed) {
        return Err(format!("{url} is a link-local address and is never allowed").into());
    }
    let ip = session.client_ip.map(|ip| ip.to_string()).unwrap_or_default();
    let mut request = rspamd_client()?
        .post(endpoint)
        .header("IP", ip)
        .header("Helo", header_text(&session.helo))
        .header("From", header_text(&session.mail_from))
        .header("Queue-Id", queue_id)
        .header("Hostname", header_text(&session.hostname));
    for recipient in recipients {
        request = request.header("Rcpt", header_text(recipient));
    }
    let sent = moqui_lib::http::send_limited(request.body(raw.to_vec()));
    let sent = sent.await.map_err(|failure| match failure {
        SendFailure::Limit(why) => SendFailure::Limit(format!("{url}: {why}")),
        SendFailure::Failed(why) => SendFailure::Failed(format!("{url}: {why}")),
    })?;
    if !sent.response.status().is_success() {
        return Err(format!("{url}: {}", sent.response.status()).into());
    }
    let body: serde_json::Value = sent.response.json().await.map_err(|err| format!("{url}: {err}"))?;
    Ok(Rspamd {
        action: body["action"].as_str().unwrap_or("no action").to_ascii_lowercase(),
        score: body["score"].as_f64().unwrap_or(0.0),
        required: body["required_score"].as_f64().unwrap_or(0.0),
    })
}

/// The Received field's `with` (RFC 3848, RFC 6531): SMTP after HELO, ESMTP after EHLO, LMTP; UTF8SMTP and UTF8LMTP
/// for SMTPUTF8; an `S` after STARTTLS.
fn received_protocol(lmtp: bool, esmtp: bool, utf8: bool, tls: bool) -> String {
    let base = match (lmtp, utf8) {
        (true, true) => "UTF8LMTP",
        (true, false) => "LMTP",
        (false, true) => "UTF8SMTP",
        (false, false) if esmtp || tls => "ESMTP",
        (false, false) => "SMTP",
    };
    format!("{base}{}", if tls { "S" } else { "" })
}

/// RFC 3461 xtext, decoded: `+XX` is the byte in upper-case hex, any other character from `!` to `~` but `+` and `=` is
/// itself (and with `utf8`, any non-ASCII character, RFC 6533). None when it does not parse or decodes to control
/// characters or bytes that are not UTF-8.
fn xtext(text: &str, utf8: bool) -> Option<String> {
    let mut out: Vec<u8> = Vec::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '+' => {
                let hex: String = chars.by_ref().take(2).collect();
                if hex.len() != 2 || !hex.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'A'..=b'F')) {
                    return None;
                }
                out.push(u8::from_str_radix(&hex, 16).ok()?);
            }
            '!'..='~' if ch != '=' => out.push(ch as u8),
            _ if utf8 && !ch.is_ascii() => out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes()),
            _ => return None,
        }
    }
    String::from_utf8(out)
        .ok()
        .filter(|decoded| !decoded.chars().any(char::is_control))
}

/// `NOTIFY`: `NEVER` alone, or some of `SUCCESS`, `FAILURE` and `DELAY` once each; upper case, joined by commas.
fn parse_notify(value: &str) -> Option<String> {
    let words: Vec<String> = value.split(',').map(str::to_ascii_uppercase).collect();
    if words == ["NEVER"] {
        return Some("NEVER".to_string());
    }
    let mut kept: Vec<String> = Vec::new();
    for word in words {
        if !matches!(word.as_str(), "SUCCESS" | "FAILURE" | "DELAY") || kept.contains(&word) {
            return None;
        }
        kept.push(word);
    }
    Some(kept.join(","))
}

/// `ORCPT=addr-type;xtext`: the type (an atom such as `rfc822` or `utf-8`) and the decoded address, `rfc822;a@x.org`.
fn parse_orcpt(value: &str) -> Option<String> {
    if value.len() > 500 {
        return None;
    }
    let (kind, address) = value.split_once(';')?;
    if kind.is_empty() || !kind.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
        return None;
    }
    let kind = kind.to_ascii_lowercase();
    let address = xtext(address, kind == "utf-8").filter(|address| !address.is_empty())?;
    Some(format!("{kind};{address}"))
}

/// `rest` after a keyword such as `FROM:`, in any case, with the spaces some clients put after the colon.
fn strip_keyword<'a>(rest: &'a str, keyword: &str) -> Option<&'a str> {
    let (head, tail) = rest.split_at_checked(keyword.len())?;
    if !head.eq_ignore_ascii_case(keyword) {
        return None;
    }
    Some(tail.trim_start())
}

/// A `<path>` and the parameters after it. The source route (`@a,@b:`) is dropped; a quoted local part may hold `>`.
/// `<>` is the null path. Control characters are not allowed.
fn parse_path(text: &str) -> Option<(String, &str)> {
    let inner = text.strip_prefix('<')?;
    let mut quoted = false;
    let mut escaped = false;
    let mut end = None;
    for (index, ch) in inner.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '>' if !quoted => {
                end = Some(index);
                break;
            }
            _ => {}
        }
    }
    let end = end?;
    let mut address = &inner[..end];
    if address.starts_with('@') {
        address = address.split_once(':').map(|(_, rest)| rest)?;
    }
    if address
        .chars()
        .any(|ch| ch.is_control() || (ch == ' ' && !address.contains('"')))
    {
        return None;
    }
    let rest = &inner[end + 1..];
    if !rest.is_empty() && !rest.starts_with(' ') {
        return None;
    }
    Some((address.to_string(), rest))
}

/// Whether `address` is longer than [`MAX_ADDRESS`]. Its local part may be over the RFC's 64 octets, as a mailing's bounce
/// address is, which holds its recipient's, and the forum's address for replies, which holds a token.
fn too_long(address: &str) -> bool {
    address.len() > MAX_ADDRESS
}

/// Text from the client for a reply or the log: at most 200 characters.
fn clip(text: &str) -> String {
    text.chars().take(200).collect()
}

#[cfg(test)]
#[path = "smtp_tests.rs"]
mod tests;
