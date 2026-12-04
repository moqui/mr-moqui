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

//! The edge wizard's TURN check (plans/archive/Edge-Node.md §5.7, "As built (E10, calls)"): from the local node, as a browser
//! would, an allocation on the edge node's TURN over UDP (or over TCP or TLS, for a TURN with no UDP listener,
//! plans/archive/Edge-Node2.md §2.3) with the credential `make#IceServers` gave, then a permission for the IP of the edge
//! node's media address, then the allocation deleted. A TURN permission is for an IP alone
//! (RFC 8656); the edge node's TURN grants one only for an IP of its allowed peers, and its rule that data goes only
//! to their ports is checked on the data, which the check sends none of. A `turn-client-proto` client on a socket of
//! its own, a few seconds at most. Over TLS the server's certificate is checked against the web's roots for the URL's
//! host, or against a pin where the caller has one.

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

use turn_client_proto::api::{Transmit, TurnClientApi, TurnConfig, TurnEvent};
use turn_client_proto::types::{TransportType, TurnCredentials};

use crate::tls_pin::{Pin, PinVerifier};

/// How long the check waits for the TURN server's answers, all together.
const WAIT: Duration = Duration::from_secs(3);
/// The port of a `turn:` URL that names none (RFC 7065).
const DEFAULT_PORT: u16 = 3478;
/// The port of a `turns:` URL that names none (RFC 7065).
const DEFAULT_TLS_PORT: u16 = 5349;

/// How the check reaches a TURN server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Transport {
    Udp,
    Tcp,
    /// TLS over TCP, a `turns:` URL
    Tls,
}

/// The TURN server of a `turn:` or `turns:` URL.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TurnServer {
    /// `host:port`, a v6 host in brackets
    pub address: String,
    /// The host alone, without brackets: the TLS server name
    pub host: String,
    pub transport: Transport,
}

/// The TURN server of a `turn:` URL (over TCP with `transport=tcp`) or a `turns:` URL (over TLS), or why it is not
/// one (a `turns:` URL with `transport=udp`, over DTLS, is not checked).
pub(crate) fn turn_server(url: &str) -> Result<TurnServer, String> {
    let url = url.trim();
    let (rest, tls) = match (url.strip_prefix("turns:"), url.strip_prefix("turn:")) {
        (Some(rest), _) => (rest, true),
        (None, Some(rest)) => (rest, false),
        (None, None) => return Err(format!("{url} is not a turn: or turns: URL")),
    };
    let (authority, query) = rest.split_once('?').unwrap_or((rest, ""));
    let transport_is = |name: &str| {
        query
            .split('&')
            .any(|part| part.trim().eq_ignore_ascii_case(&format!("transport={name}")))
    };
    let transport = match (tls, transport_is("tcp")) {
        (true, _) if transport_is("udp") => return Err(format!("{url} is TURN over DTLS, which is not checked")),
        (true, _) => Transport::Tls,
        (false, true) => Transport::Tcp,
        (false, false) => Transport::Udp,
    };
    let authority = authority.trim();
    let (host, port) = match authority.strip_prefix('[') {
        // [v6] or [v6]:port
        Some(v6) => {
            let Some((host, after)) = v6.split_once(']') else {
                return Err(format!("{url} has no host"));
            };
            (format!("[{host}]"), after.strip_prefix(':').unwrap_or(""))
        }
        None => match authority.rsplit_once(':') {
            Some((host, port)) => (host.to_string(), port),
            None => (authority.to_string(), ""),
        },
    };
    if host.is_empty() || host == "[]" {
        return Err(format!("{url} has no host"));
    }
    let port: u16 = if port.is_empty() {
        if tls {
            DEFAULT_TLS_PORT
        } else {
            DEFAULT_PORT
        }
    } else {
        port.parse().map_err(|_| format!("{url} has no port number"))?
    };
    Ok(TurnServer {
        address: format!("{host}:{port}"),
        host: host.trim_start_matches('[').trim_end_matches(']').to_string(),
        transport,
    })
}

/// The connection to the TURN server: a UDP socket, or a TCP stream (in the clear or in TLS) that carries its messages
/// framed.
enum Conn {
    Udp(UdpSocket),
    Tcp(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Conn {
    fn send(&mut self, data: &[u8]) {
        let _ = match self {
            Conn::Udp(socket) => socket.send(data).map(drop),
            Conn::Tcp(stream) => stream.write_all(data),
            Conn::Tls(stream) => stream.write_all(data).and_then(|()| stream.flush()),
        };
    }

    /// What came within the read timeout; none on a timeout, an error or a closed stream.
    fn recv(&mut self, buf: &mut [u8]) -> Option<usize> {
        match self {
            Conn::Udp(socket) => socket.recv(buf).ok(),
            Conn::Tcp(stream) => stream.read(buf).ok().filter(|n| *n > 0),
            Conn::Tls(stream) => stream.read(buf).ok().filter(|n| *n > 0),
        }
    }
}

fn refused(server: SocketAddr) -> String {
    format!(
        "The edge node's TURN at {server} refused the allocation: its media-server/turn-server@auth-secret is not the one its link handed \
         this node, or the credential expired"
    )
}

/// An allocation on the TURN server of `url` with `username` and `credential`, then a permission for the IP of `peer`
/// (`ip:port`), then the allocation deleted: what was allocated, or why not. Over TLS (a `turns:` URL) the server's
/// certificate is checked against `pin` when there is one, else against the web's roots for the URL's host.
pub(crate) fn probe(
    url: &str,
    username: &str,
    credential: &str,
    peer: &str,
    pin: Option<Pin>,
) -> Result<String, String> {
    let turn = turn_server(url)?;
    let server_text = &turn.address;
    let server: SocketAddr = server_text
        .to_socket_addrs()
        .map_err(|err| format!("{server_text} did not resolve: {err}"))?
        .next()
        .ok_or_else(|| format!("{server_text} has no address"))?;
    let peer: SocketAddr = peer
        .trim()
        .parse()
        .map_err(|_| format!("The media address {peer} is not an address and port"))?;
    let any: SocketAddr = if server.is_ipv4() {
        SocketAddr::from(([0, 0, 0, 0], 0))
    } else {
        SocketAddr::from(([0_u16; 8], 0))
    };
    let mut config = TurnConfig::new(TurnCredentials::new(username, credential));
    config.set_anonymous_username(turn_client_proto::stun::auth::Feature::Disabled);
    let unreachable = |err: std::io::Error| format!("The TURN server {server} cannot be reached: {err}");
    if turn.transport != Transport::Udp {
        let stream = TcpStream::connect_timeout(&server, WAIT).map_err(unreachable)?;
        let local = stream.local_addr().map_err(unreachable)?;
        let conn = if turn.transport == Transport::Tls {
            Conn::Tls(Box::new(tls(stream, &turn.host, pin, server)?))
        } else {
            Conn::Tcp(stream)
        };
        let short = match &conn {
            Conn::Tls(tls) => tls.sock.set_read_timeout(Some(Duration::from_millis(20))),
            Conn::Tcp(stream) => stream.set_read_timeout(Some(Duration::from_millis(20))),
            Conn::Udp(_) => Ok(()),
        };
        short.map_err(unreachable)?;
        // TURN over TLS frames its messages as over TCP (RFC 8656 §6.2.1)
        let client = turn_client_proto::tcp::TurnClientTcp::allocate(local, server, config);
        return run(client, conn, TransportType::Tcp, server, local, peer);
    }
    let socket = UdpSocket::bind(any).map_err(|err| format!("No UDP socket for the TURN check: {err}"))?;
    socket
        .connect(server)
        .and_then(|()| socket.set_read_timeout(Some(Duration::from_millis(20))))
        .map_err(unreachable)?;
    let local = socket
        .local_addr()
        .map_err(|err| format!("No UDP socket for the TURN check: {err}"))?;
    let client = turn_client_proto::udp::TurnClientUdp::allocate(local, server, config);
    run(client, Conn::Udp(socket), TransportType::Udp, server, local, peer)
}

/// The TLS of a `turns:` URL on `stream` to `host`, its handshake done: the certificate checked against `pin`, or
/// against the web's roots for `host`.
fn tls(
    mut stream: TcpStream,
    host: &str,
    pin: Option<Pin>,
    server: SocketAddr,
) -> Result<rustls::StreamOwned<rustls::ClientConnection, TcpStream>, String> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .map_err(|err| format!("No TLS for the TURN check: {err}"))?;
    let config = match pin {
        Some(pin) => builder
            .dangerous()
            .with_custom_certificate_verifier(PinVerifier::new(pin, false, &provider))
            .with_no_client_auth(),
        None => {
            let roots = rustls::RootCertStore {
                roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
            };
            builder.with_root_certificates(roots).with_no_client_auth()
        }
    };
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|err| format!("{host} is not a TLS server name: {err}"))?;
    let mut conn = rustls::ClientConnection::new(Arc::new(config), name)
        .map_err(|err| format!("No TLS for the TURN check: {err}"))?;
    stream
        .set_read_timeout(Some(WAIT))
        .map_err(|err| format!("The TURN server {server} cannot be reached: {err}"))?;
    while conn.is_handshaking() {
        conn.complete_io(&mut stream)
            .map_err(|err| format!("The TLS of the edge node's TURN at {server} did not complete for {host}: {err}"))?;
    }
    Ok(rustls::StreamOwned::new(conn, stream))
}

/// [`probe`]'s exchange on `conn` with the client `client` of its transport.
fn run<C: TurnClientApi>(
    mut client: C,
    mut conn: Conn,
    transport: TransportType,
    server: SocketAddr,
    local: SocketAddr,
    peer: SocketAddr,
) -> Result<String, String> {
    let start = Instant::now();
    let now = || turn_client_proto::types::Instant::from_nanos(i64::try_from(start.elapsed().as_nanos()).unwrap_or(0));
    let send = |client: &mut C, conn: &mut Conn| {
        while let Some(transmit) = client.poll_transmit(now()) {
            conn.send(transmit.data.as_ref());
        }
    };
    let mut buf = [0_u8; 2048];
    let mut relayed = None;
    // a server that answers a credential it does not take with no allocation, rather than an error
    let mut answered = false;
    let outcome = loop {
        if start.elapsed() > WAIT {
            break Err(match relayed {
                None if answered => refused(server),
                None => format!(
                    "The edge node's TURN at {server} did not answer in {} s",
                    WAIT.as_secs()
                ),
                Some(relayed) => format!(
                    "The edge node's TURN allocated {relayed} but did not answer for a permission for {} in {} s",
                    peer.ip(),
                    WAIT.as_secs()
                ),
            });
        }
        let _ = client.poll(now());
        send(&mut client, &mut conn);
        if let Some(n) = conn.recv(&mut buf) {
            answered = true;
            let transmit = Transmit {
                data: &buf[..n],
                transport,
                from: server,
                to: local,
            };
            let _ = client.recv(transmit, now());
        }
        let mut done = None;
        while let Some(event) = client.poll_event() {
            match event {
                TurnEvent::AllocationCreated(_, address) => {
                    relayed = Some(address);
                    // the relay is UDP whatever the client's transport
                    if let Err(err) = client.create_permission(TransportType::Udp, peer.ip(), now()) {
                        done = Some(Err(format!("A permission for {} was not asked: {err}", peer.ip())));
                    }
                }
                TurnEvent::AllocationCreateFailed(_) => done = Some(Err(refused(server))),
                TurnEvent::PermissionCreated(_, ip) if ip == peer.ip() => {
                    done = Some(Ok(format!(
                        "The edge node's TURN at {server} allocated {} for this node's credential and grants a \
                         permission for its media address's IP {ip}",
                        relayed.map(|address| address.to_string()).unwrap_or_default()
                    )));
                }
                TurnEvent::PermissionCreateFailed(_, ip) if ip == peer.ip() => {
                    done = Some(Err(format!(
                        "The edge node's TURN allocated, but refused a permission for {ip}, the IP of its media address \
                         {peer}: its TURN allows only its media node's address (media-server@public-address there, or \
                         media-server/turn-server@allowed-peers)"
                    )));
                }
                _ => {}
            }
        }
        if let Some(done) = done {
            break done;
        }
    };
    // an allocation made is given back at once, rather than left to its lifetime
    if relayed.is_some() && client.delete(now()).is_ok() {
        send(&mut client, &mut conn);
    }
    outcome
}

#[cfg(test)]
#[path = "turn_probe_tests.rs"]
mod tests;
