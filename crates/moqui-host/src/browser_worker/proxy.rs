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

//! The session's filtering proxy (plans/archive/Assist-Presenter.md §2.9): a forward proxy on a loopback port that the
//! content tab's Chromium sends every request to (`--proxy-server`, with `<-loopback>` so loopback is not bypassed).
//! It takes `CONNECT host:port` (https and wss) and absolute-URI HTTP/1.1 requests (plain http, sent on in origin form
//! with `Connection: close`). Each target is decided by [`decide`] and, for an external host, by its addresses
//! ([`addresses_allowed`]); the proxy then connects to an address it checked, so a check and its connect use the
//! same address. A refusal is a `403` with a short body.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use moqui_lib::error::Error;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use super::protocol::Policy;

/// Largest request head read before the target is known.
const MAX_HEAD: usize = 16 * 1024;
/// How long a client may take to send its request head, and a connect may take.
const HEAD_WAIT: Duration = Duration::from_secs(15);

/// What the proxy does with a target before resolving it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    /// One of the server's own origins: allowed whatever its addresses are.
    Origin,
    /// A public host, allowed only when each of its addresses is public ([`addresses_allowed`]).
    External,
    Refused(&'static str),
}

/// The decision for `host:port` under `policy`: an origin of the server; else, with external sites off, refused;
/// else a blocked domain, a domain off a non-empty allow list, or a port other than 80 and 443 is refused, and the
/// rest is external.
#[must_use]
pub(crate) fn decide(policy: &Policy, host: &str, port: u16) -> Decision {
    let host = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host.is_empty() {
        return Decision::Refused("no host");
    }
    if policy.origins.iter().any(|origin| origin_matches(origin, &host, port)) {
        return Decision::Origin;
    }
    if !policy.external {
        return Decision::Refused("only this server's own apps are open to the presenter");
    }
    if port != 80 && port != 443 {
        return Decision::Refused("only ports 80 and 443 are open on external sites");
    }
    if policy.block.iter().any(|domain| in_domain(&host, domain)) {
        return Decision::Refused("this site is blocked for the presenter");
    }
    if !policy.allow.is_empty() && !policy.allow.iter().any(|domain| in_domain(&host, domain)) {
        return Decision::Refused("this site is not on the presenter's allow list");
    }
    Decision::External
}

/// Whether every address of an external host is public: none internal, link-local or a metadata address.
#[must_use]
pub(crate) fn addresses_allowed(addresses: &[SocketAddr]) -> bool {
    !addresses.is_empty()
        && addresses.iter().all(|address| {
            let ip: IpAddr = address.ip();
            !moqui_lib::net::internal_address(ip) && !moqui_lib::net::link_local_address(ip)
        })
}

/// Whether `origin` (`scheme://host[:port]`) is `host` and `port`.
fn origin_matches(origin: &str, host: &str, port: u16) -> bool {
    let Some((scheme, rest)) = origin.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let (origin_host, origin_port) = split_host_port(authority, default_port(scheme));
    origin_host.eq_ignore_ascii_case(host) && origin_port == Some(port)
}

/// The port of `scheme` when an authority has none.
fn default_port(scheme: &str) -> u16 {
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("ws") {
        80
    } else {
        443
    }
}

/// `host` and its port from an authority (`host`, `host:port`, `[v6]:port`), with `default` when it names none; the
/// port is `None` when it is not a number.
fn split_host_port(authority: &str, default: u16) -> (String, Option<u16>) {
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    if let Some(rest) = authority.strip_prefix('[') {
        let (host, after) = rest.split_once(']').unwrap_or((rest, ""));
        let port = match after.strip_prefix(':') {
            Some(port) => port.parse().ok(),
            None => Some(default),
        };
        return (host.to_ascii_lowercase(), port);
    }
    match authority.rsplit_once(':') {
        Some((host, port)) => (host.to_ascii_lowercase(), port.parse().ok()),
        None => (authority.to_ascii_lowercase(), Some(default)),
    }
}

/// Whether `host` is `domain` or one of its subdomains.
fn in_domain(host: &str, domain: &str) -> bool {
    let domain = domain.trim().trim_start_matches('.').trim_end_matches('.');
    !domain.is_empty() && (host == domain || host.ends_with(&format!(".{domain}")))
}

/// A request head's target: a `CONNECT` tunnel to `host:port`, or a plain HTTP request to `host:port` sent on with
/// `head` (its request line in origin form, `Connection: close`).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Tunnel { host: String, port: u16 },
    Plain { host: String, port: u16, head: Vec<u8> },
}

/// Parse a request head (through its blank line) into its [`Target`].
///
/// # Errors
///
/// Why the head is not one the proxy takes.
pub(crate) fn parse_head(head: &[u8]) -> Result<Target, &'static str> {
    let text = std::str::from_utf8(head).map_err(|_| "a request head that is not text")?;
    let mut lines = text.split("\r\n");
    let request_line = lines.next().ok_or("an empty request")?;
    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next()) else {
        return Err("a bad request line");
    };
    if !version.starts_with("HTTP/1.") {
        return Err("only HTTP/1.x");
    }
    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = split_host_port(target, 443);
        let port = port.ok_or("a bad port")?;
        return Ok(Target::Tunnel { host, port });
    }
    let rest = target
        .strip_prefix("http://")
        .ok_or("only http:// requests and CONNECT tunnels")?;
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/"),
    };
    let (host, port) = split_host_port(authority, 80);
    let port = port.ok_or("a bad port")?;
    let mut out = format!("{method} {path} {version}\r\n");
    for line in lines {
        if line.is_empty() {
            break;
        }
        let name = line.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "connection" | "proxy-connection" | "keep-alive" | "proxy-authorization"
        ) {
            continue;
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    out.push_str("Connection: close\r\n\r\n");
    Ok(Target::Plain {
        host,
        port,
        head: out.into_bytes(),
    })
}

/// A proxy listening on a loopback port; it stops when dropped.
pub(crate) struct Proxy {
    pub(crate) port: u16,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Proxy {
    /// Listen on `127.0.0.1:0` under `policy`.
    ///
    /// # Errors
    ///
    /// Returns an error when the port cannot be opened.
    pub(crate) async fn start(policy: Arc<Policy>) -> Result<Self, Error> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|err| Error::new(format!("could not open the presenter's proxy: {err}")))?;
        let port = listener
            .local_addr()
            .map_err(|err| Error::new(format!("the presenter's proxy has no address: {err}")))?
            .port();
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let policy = Arc::clone(&policy);
                tokio::spawn(async move {
                    if let Err(why) = serve(stream, &policy).await {
                        tracing::debug!("presenter proxy: {why}");
                    }
                });
            }
        });
        Ok(Self { port, task })
    }
}

/// One client connection: read its head, decide, connect, then copy both ways.
async fn serve(mut client: TcpStream, policy: &Policy) -> Result<(), String> {
    let head = tokio::time::timeout(HEAD_WAIT, read_head(&mut client))
        .await
        .map_err(|_| "no request head in time".to_string())??;
    let Some((head_len, buffered)) = head else {
        return Ok(());
    };
    let target = match parse_head(&buffered[..head_len]) {
        Ok(target) => target,
        Err(why) => return refuse(&mut client, why).await,
    };
    let (host, port) = match &target {
        Target::Tunnel { host, port } | Target::Plain { host, port, .. } => (host.clone(), *port),
    };
    let decision = decide(policy, &host, port);
    if let Decision::Refused(why) = decision {
        tracing::info!(%host, port, "presenter proxy refused: {why}");
        return refuse(&mut client, why).await;
    }
    let lookup = format!("{host}:{port}");
    let addresses: Vec<SocketAddr> = tokio::task::spawn_blocking(move || {
        use std::net::ToSocketAddrs as _;
        lookup.to_socket_addrs().map(Iterator::collect).unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    if decision == Decision::External && !addresses_allowed(&addresses) {
        tracing::info!(%host, port, "presenter proxy refused: an internal address");
        return refuse(&mut client, "this name has an internal address").await;
    }
    if addresses.is_empty() {
        return refuse(&mut client, "this name has no address").await;
    }
    // each in turn: localhost may name ::1 first where the server listens on IPv4 alone
    let mut upstream = None;
    for address in addresses {
        if let Ok(Ok(stream)) = tokio::time::timeout(HEAD_WAIT, TcpStream::connect(address)).await {
            upstream = Some(stream);
            break;
        }
    }
    let Some(mut upstream) = upstream else {
        return refuse(&mut client, "the site did not answer").await;
    };
    match target {
        Target::Tunnel { .. } => {
            client
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .await
                .map_err(|err| err.to_string())?;
            // bytes the client sent after the head belong to the tunnel
            upstream
                .write_all(&buffered[head_len..])
                .await
                .map_err(|err| err.to_string())?;
        }
        Target::Plain { head, .. } => {
            upstream.write_all(&head).await.map_err(|err| err.to_string())?;
            upstream
                .write_all(&buffered[head_len..])
                .await
                .map_err(|err| err.to_string())?;
        }
    }
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    Ok(())
}

/// Read until the blank line ending a request head; the head's length and every byte read. `None` when the client
/// closed first.
async fn read_head(client: &mut TcpStream) -> Result<Option<(usize, Vec<u8>)>, String> {
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 4096];
    loop {
        let read = client.read(&mut chunk).await.map_err(|err| err.to_string())?;
        if read == 0 {
            return Ok(None);
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(at) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            return Ok(Some((at + 4, buffer)));
        }
        if buffer.len() > MAX_HEAD {
            return Err("a request head over the limit".to_string());
        }
    }
}

async fn refuse(client: &mut TcpStream, why: &str) -> Result<(), String> {
    let body = format!("The Assist presenter may not open this: {why}.\n");
    let answer = format!(
        "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    client.write_all(answer.as_bytes()).await.map_err(|err| err.to_string())
}

#[cfg(test)]
#[path = "proxy_tests.rs"]
mod tests;
