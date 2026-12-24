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

//! Byte tunnels down an edge link, on the edge node (plans/archive/Edge-Node.md §5.2, §5.3). Each is an extended CONNECT
//! (RFC 8441, `:protocol` `moqui-tunnel`) on the node's down connection, with its kind in a header; the local node
//! picks the listener it goes to, so the edge node never names an address and is no open proxy.
//!
//! - **Passthrough** ([`super::TUNNEL_HTTPS`]): a passthrough host's connection, read up to its ClientHello by the
//!   HTTPS listener ([`super::accept`]). A PROXY v2 header with the client's address goes first, then the ClientHello's
//!   bytes, then both ways as they come. The local node ends the TLS with its own certificate.
//! - **SSH** ([`super::TUNNEL_SSH`]): each connection to `edge@ssh-tunnel-port`, to the SSH server of the one active
//!   pairing (refused with several, and while it is away).
//! - **XMPP** ([`super::TUNNEL_XMPP`], [`super::TUNNEL_XMPPS`]): each connection to `edge@xmpp-port` (STARTTLS) or
//!   `edge@xmpp-tls-port` (direct TLS), to the XMPP server of the local node whose XMPP domain the connection names
//!   (plans/archive/Edge-Node2.md §4.1, E16: the TLS server name on the direct TLS port, the stream header's `to` on the
//!   STARTTLS port; that node's `xmpp-server@domain` while its `xmpp-server@enabled` is true), which ends the TLS (§5.4). The edge node reads only that, sees no stanza,
//!   and channel binding works as on the local node's own ports. An all-in-one node's own XMPP ports do the same for
//!   its pairings' domains ([`xmpp_to_pairing`]), so one pair of ports serves every domain.
//! - The conf's ports above are the listener registry's "Edge tunnels" entry's, opened, closed and moved while the
//!   server runs, each with a stop of its own ([`ConfTunnels`], `crate::listeners`, plans/archive/Runtime-Config.md RC8).
//! - **A port per pairing** ([`watch_rows`], E16): each `moqui.edge.EdgePort` row, an SSH or XMPP port whose
//!   connections go to its pairing only, opened and closed as the System app sets the rows.
//! - **SMTP on a front node** ([`super::TUNNEL_SMTP`], plans/archive/Edge-Node2.md §4.7, E19): an `EdgePort` row of kind `smtp`,
//!   on a front node only (port 25 before an edge cluster): a PROXY v2 header with the client's address goes first,
//!   then the client's SMTP, which the member's own SMTP listener serves as its mail edge. The member takes the client
//!   from that header only because it came down its own front link (`crate::smtp::serve_tunneled`); its own port never
//!   reads one unless its conf says so.
//!
//! Each tunnel goes to one member of the pairing's pool, by the client's address (an IPv6 one by its /64,
//! plans/archive/Edge-Node2.md §4.4): a client's connections stay on one member, whose XMPP sessions are its own. Any member
//! may still take a client's next connection after a failover, so the members of a pool share one SSH host key
//! (`ssh-server@host-key`, runtime/conf/local-cluster). A tunnel that is not opened counts toward setting its member aside,
//! and a client the pairing banned (shared bans, §4.3) is refused as its requests to the pairing's hosts are. A
//! passthrough tunnel for an edge member's link name on a front goes to that member alone ([`super::accept`]).

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::{Arc, Weak};

use hyper_util::rt::TokioIo;
use moqui_core::context::ExecutionContextFactory;
use moqui_core::edge::ports::{EdgePort, PortState};
use moqui_lib::source_guard::{SlotRefused, SourceSlots};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _};
use tokio::net::TcpStream;

use super::accept::EdgeServer;
use super::balance::Affinity;
use super::{
    CLIENT_HEADER, TUNNEL_HEADER, TUNNEL_HTTPS, TUNNEL_PROTOCOL, TUNNEL_SMTP, TUNNEL_SSH, TUNNEL_XMPP, TUNNEL_XMPPS,
};

/// SMTP connections piped at once through a front's mail port: other mail servers' deliveries, short-lived; each
/// member's own SMTP limits apply behind it.
const MAX_SMTP_TUNNELS: usize = 128;
/// XMPP client connections piped at once, STARTTLS and direct TLS together. Clients stay connected, so this is a good
/// part of what a link may hold (768 tunnels and WebSockets); the local node's own limits apply behind it.
pub(crate) const MAX_XMPP_TUNNELS: usize = 256;

/// Open a tunnel of `kind` down `node`'s link for `client`, to the member of its pool the client's address chooses, or
/// to `member` alone (an edge member's link name, plans/archive/Edge-Node2.md §4.7).
async fn open(
    server: &EdgeServer,
    node: &str,
    member: Option<&str>,
    kind: &'static str,
    client: SocketAddr,
) -> Result<TokioIo<hyper::upgrade::Upgraded>, String> {
    let picked = match member {
        Some(member) => server
            .link_to_member(node, member)
            .map_err(|_| format!("{node} member {member} is not linked"))?,
        None => server
            .link_of(node, Affinity::Address(client.ip()))
            .map_err(|_| format!("{node} is not linked"))?,
    };
    let mut send = picked.send.clone();
    let request = http::Request::builder()
        .method(http::Method::CONNECT)
        .version(http::Version::HTTP_2)
        .uri(super::origin())
        .header(TUNNEL_HEADER, kind)
        .header(CLIENT_HEADER, client.to_string())
        .extension(hyper::ext::Protocol::from_static(TUNNEL_PROTOCOL))
        .body(tonic::body::Body::empty())
        .map_err(|err| format!("the tunnel request: {err}"))?;
    // Err with whether the member answered: a refusal (it serves no such tunnel) is not a failure of the member
    let opened = async {
        send.ready()
            .await
            .map_err(|err| (format!("{node}'s link: {err}"), false))?;
        let response = send
            .send_request(request)
            .await
            .map_err(|err| (format!("{node}'s link: {err}"), false))?;
        if !response.status().is_success() {
            return Err((format!("{node} refused the {kind} tunnel: {}", response.status()), true));
        }
        hyper::upgrade::on(response)
            .await
            .map_err(|err| (format!("{node}'s {kind} tunnel: {err}"), false))
    };
    server.count_member("moqui.edgelink.requests", kind, node, &picked.member);
    match tokio::time::timeout(server.config().open_timeout, opened).await {
        Ok(Ok(upgraded)) => {
            server.succeeded(&picked);
            Ok(TokioIo::new(upgraded))
        }
        Ok(Err((err, answered))) => {
            if answered {
                server.succeeded(&picked);
            } else {
                server.failed(&picked, kind);
            }
            Err(err)
        }
        Err(_) => {
            server.failed(&picked, kind);
            Err(format!("{node} did not open the {kind} tunnel in time"))
        }
    }
}

/// Pipe `a` and `b` both ways until either closes or `stop` ends.
async fn pipe<A, B>(stop: impl std::future::Future<Output = ()>, a: &mut A, b: &mut B)
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    tokio::select! {
        piped = tokio::io::copy_bidirectional(a, b) => {
            if let Err(err) = piped {
                tracing::trace!("edge tunnel ended: {err}");
            }
        }
        () = stop => {}
    }
}

/// A passthrough host's connection from `remote`, whose first bytes, `hello`, were read already: down `node`'s link
/// behind a PROXY v2 header, to `member` alone for an edge member's link name (plans/archive/Edge-Node2.md §4.7), until it
/// closes, the listeners stop, or `closing` (the closing of the listener it came over) turns true.
pub(crate) async fn passthrough(
    server: Arc<EdgeServer>,
    stream: TcpStream,
    hello: Vec<u8>,
    node: &str,
    member: Option<&str>,
    remote: SocketAddr,
    closing: tokio::sync::watch::Receiver<bool>,
) {
    let local = stream
        .local_addr()
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 0)));
    relay_to(server, stream, hello, (node, member), (remote, local), Some(closing)).await;
}

/// [`passthrough`] on any stream, whose address on this node is `local`: also a passthrough tunnel a front node sent
/// down this node's own link, for a passthrough host of a node linked here (plans/archive/Edge-Node2.md §4.7, `down.rs`).
pub(crate) async fn relay_passthrough<S>(
    server: Arc<EdgeServer>,
    stream: S,
    hello: Vec<u8>,
    node: &str,
    remote: SocketAddr,
    local: SocketAddr,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    relay_to(server, stream, hello, (node, None), (remote, local), None).await;
}

/// [`relay_passthrough`] to `node`'s pool, or to one member of it, from `remote` to `local`, until the listeners stop
/// or, with `closing`, its listener closes.
async fn relay_to<S>(
    server: Arc<EdgeServer>,
    stream: S,
    hello: Vec<u8>,
    (node, member): (&str, Option<&str>),
    (remote, local): (SocketAddr, SocketAddr),
    closing: Option<tokio::sync::watch::Receiver<bool>>,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    // a link name's tunnels have a budget of their own, so a flood of a pairing's passthrough hosts leaves its members'
    // links room (plans/archive/Edge-Node2.md §4.7)
    let budget = match member {
        Some(member) => format!("{node} link name of {member}"),
        None => node.to_string(),
    };
    let Some(_active) = server.opened(&budget, TUNNEL_HTTPS) else {
        return;
    };
    let tunnel = match open(&server, node, member, TUNNEL_HTTPS, remote).await {
        Ok(tunnel) => tunnel,
        Err(err) => {
            server.count("moqui.edgelink.refused", TUNNEL_HTTPS);
            tracing::debug!("Edge passthrough from {remote}: {err}");
            return;
        }
    };
    relay(
        stopped(server.shutdown(), closing),
        stream,
        tunnel,
        &hello,
        remote,
        local,
    )
    .await;
}

/// Write a PROXY v2 header naming `client` (to `local`, the edge node's address) and the bytes read already on
/// `tunnel`, then pipe `stream` and `tunnel` both ways until `stop` ends.
async fn relay<S, T>(
    stop: impl std::future::Future<Output = ()>,
    mut stream: S,
    mut tunnel: T,
    hello: &[u8],
    client: SocketAddr,
    local: SocketAddr,
) where
    S: AsyncRead + AsyncWrite + Unpin,
    T: AsyncRead + AsyncWrite + Unpin,
{
    let mut head = crate::proxy_header::v2(client, local);
    head.extend_from_slice(hello);
    if tunnel.write_all(&head).await.is_err() || tunnel.flush().await.is_err() {
        return;
    }
    pipe(stop, &mut stream, &mut tunnel).await;
}

/// Where a tunnel port's connections go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PortRoute {
    /// To the one active pairing; refused while none or several are paired, and while that one is away (the conf's
    /// SSH port). Which pairings are linked never decides it, so one away never sends its traffic to another.
    OnlyPairing,
    /// To the pairing whose XMPP domain the connection names ([`xmpp_route`]): the conf's XMPP ports.
    ByDomain,
    /// To this pairing: an `EdgePort` row (E16).
    Pairing(Arc<str>),
}

/// The node a tunnel port's connection goes to: the one active pairing (the host table's, as
/// `EdgeServer::only_pairing_link` counts them); none when none or several are paired. A pairing that is away is
/// refused when its tunnel is opened.
fn only_pairing(server: &EdgeServer) -> Result<String, String> {
    match server.hosts.active().as_slice() {
        [only] => Ok(only.clone()),
        [] => Err("no local node is paired".to_string()),
        _ => Err("several local nodes are paired; give each its own port (System, Edge Clients, Ports)".to_string()),
    }
}

/// Where an XMPP client's connection goes on a port of every domain (plans/archive/Edge-Node2.md §4.1, E16).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum XmppRoute {
    /// Down this pairing's link.
    Pairing(String),
    /// To this node's own XMPP server (an all-in-one node's own domain).
    Own,
    /// Refused, with why (for the log).
    Refused(String),
}

/// Where an XMPP connection naming `domain` goes: to the one pairing whose Configure named that XMPP domain
/// (`pairings`, each pairing and its domain); else to this node's own server when it has one (`own`, an all-in-one
/// node's `xmpp-server@domain`) and the connection names it, a subdomain of it, or none; else, while exactly one pairing is
/// active (`active`), to it, as before a node named its domain, linked or not (an away one is refused when its tunnel
/// opens, never sent to another). A domain two pairings name is refused.
pub(crate) fn xmpp_route(
    domain: Option<&str>,
    own: Option<&str>,
    pairings: &[(String, String)],
    active: &[String],
) -> XmppRoute {
    if let Some(domain) = domain {
        let named: Vec<&str> = pairings
            .iter()
            .filter(|(_, held)| !held.is_empty() && held.eq_ignore_ascii_case(domain))
            .map(|(node, _)| node.as_str())
            .collect();
        match named.as_slice() {
            [node] => return XmppRoute::Pairing((*node).to_string()),
            [] => {}
            several => {
                return XmppRoute::Refused(format!("{domain} is named by the local nodes {}", several.join(", ")))
            }
        }
    }
    if let Some(own) = own.filter(|own| !own.is_empty()) {
        let ours = domain.is_none_or(|domain| domain == own || domain.ends_with(&format!(".{own}")));
        if ours {
            return XmppRoute::Own;
        }
    }
    match active {
        [only] => XmppRoute::Pairing(only.clone()),
        _ => XmppRoute::Refused(match domain {
            Some(domain) => format!("no local node set up XMPP for {domain}"),
            None => "the connection names no XMPP domain and several local nodes are paired".to_string(),
        }),
    }
}

/// Each active pairing and the XMPP domain of its last Configure (`xmppDomain`), lower case, from the rows: for the
/// offer. A connection reads the host table's copy (`Hosts::xmpp_domains`), which Configure keeps current, and
/// Configure refuses a domain another pairing named first.
pub(crate) fn xmpp_domains(
    facade: &moqui_core::entity::EntityFacade,
) -> Result<Vec<(String, String)>, moqui_lib::error::Error> {
    let rows = facade
        .find("moqui.edge.EdgeClient")?
        .eq("statusId", moqui_lib::object::Value::string("EdgeClientActive"))
        .select_field("pairedNodeId")
        .select_field("setupJson")
        .disable_authz()
        .list()?;
    Ok(rows
        .values()
        .iter()
        .map(|row| {
            let text = |field: &str| {
                row.get(field)
                    .map(moqui_lib::object::to_plain_string)
                    .unwrap_or_default()
            };
            let setup: serde_json::Value = serde_json::from_str(&text("setupJson")).unwrap_or_default();
            let domain = setup["xmppDomain"]
                .as_str()
                .and_then(super::xmpp_domain::host_name)
                .unwrap_or_default();
            (text("pairedNodeId"), domain)
        })
        .collect())
}

/// This node's own XMPP domain while its own XMPP server runs (an all-in-one node), lower case.
fn own_xmpp_domain(factory: &ExecutionContextFactory, direct: bool) -> Option<String> {
    let domain = moqui_core::comms::xmpp_domain(factory)?;
    (crate::xmpp::running(factory, direct))
        .then(|| super::xmpp_domain::host_name(&domain))
        .flatten()
}

/// Where the XMPP connection naming `domain` goes on this node ([`xmpp_route`]), from the host table (no database
/// read per connection). `own_ports` is a connection to this node's own XMPP port, which never falls to the one
/// pairing: what names none of a pairing's is the server's own.
pub(crate) fn route_xmpp(
    server: &EdgeServer,
    factory: &Weak<ExecutionContextFactory>,
    domain: Option<&str>,
    direct: bool,
    own_ports: bool,
) -> XmppRoute {
    let own = factory.upgrade().and_then(|factory| own_xmpp_domain(&factory, direct));
    let active = if own_ports { Vec::new() } else { server.hosts.active() };
    xmpp_route(domain, own.as_deref(), &server.hosts.xmpp_domains(), &active)
}

/// A port whose connections each go down a link as a byte tunnel of one kind.
pub(crate) struct TunnelPort {
    pub(crate) kind: &'static str,
    pub(crate) bind: SocketAddr,
    pub(crate) route: PortRoute,
    /// Connections piped at once, shared by the ports of one service ([`port_slots`]).
    pub(crate) slots: SourceSlots,
}

/// The places of a tunnel port: `total` connections at once, at most a quarter of them (four at least) from one source
/// (an IPv6 /64 is one), so one address never holds the whole port. A quarter of the usual 256 is as many as web
/// protection lets one client open by default, and more than the local nodes' own servers take from one address.
pub(crate) fn port_slots(total: usize) -> SourceSlots {
    SourceSlots::new(total, (total / 4).max(4))
}

/// What the edge node's conf tunnel ports are opened with (plans/archive/Runtime-Config.md RC8): [`super::start`] makes it on a
/// node that takes links, and the listener registry's "Edge tunnels" entry opens and closes each port with it while the
/// server runs: SSH to the one active pairing (at most `max_ssh_tunnels` at once), and XMPP's STARTTLS and direct TLS
/// ports, each connection by the XMPP domain it names (at most [`MAX_XMPP_TUNNELS`] at once, the two together). All of
/// them also count toward the link's own limit of tunnels (`accept::MAX_TUNNELS_PER_NODE`). The ports of one pairing
/// each are `EdgePort` rows ([`watch_rows`]).
#[derive(Clone)]
pub(crate) struct ConfTunnels {
    pub(crate) server: Arc<EdgeServer>,
    /// The web protection, which admits each connection first.
    pub(crate) guard: Arc<crate::guard::Guard>,
    pub(crate) factory: Weak<ExecutionContextFactory>,
}

/// The conf tunnel ports that run now, by kind, as the listener registry's entry last opened them: what the offer names
/// ([`conf_port`]). A factory extension.
#[derive(Default)]
struct ConfPorts(std::sync::Mutex<Vec<(&'static str, SocketAddr)>>);

/// Keep the conf tunnel ports that run now on `factory`, for the offer.
pub(crate) fn set_conf_ports(factory: &ExecutionContextFactory, ports: Vec<(&'static str, SocketAddr)>) {
    *moqui_lib::sync::lock(&factory.extension(|_| ConfPorts::default()).0) = ports;
}

/// The conf tunnel port of `kind` that runs now on `factory`, none while it is off.
pub(crate) fn conf_port(factory: &ExecutionContextFactory, kind: &str) -> Option<SocketAddr> {
    let ports = factory.extension_if_present::<ConfPorts>()?;
    let ports = moqui_lib::sync::lock(&ports.0);
    ports
        .iter()
        .find(|(running, _)| *running == kind)
        .map(|(_, address)| *address)
}

/// The tunnel kind of a row's `tunnelKind`.
fn row_kind(kind: &str) -> Option<&'static str> {
    [TUNNEL_SSH, TUNNEL_XMPP, TUNNEL_XMPPS, TUNNEL_SMTP]
        .into_iter()
        .find(|known| *known == kind)
}

/// The hosts a row's port listens on, by its kind ([`row_bind`]).
const ROW_HOSTS: [&str; 3] = ["edge@ssh-tunnel-host", "edge@smtp-tunnel-host", "edge@xmpp-host"];

/// The hosts the rows' ports listen on now: a change of one, while the server runs, binds those ports again there.
fn row_hosts() -> Vec<String> {
    ROW_HOSTS
        .iter()
        .map(|name| moqui_core::context::conf_env::setting_or_property(name))
        .collect()
}

/// Where a row's port listens: on `edge@ssh-tunnel-host` for SSH, `edge@smtp-tunnel-host` for SMTP and
/// `edge@xmpp-host` for XMPP, every address while it is empty.
fn row_bind(kind: &str, port: u16) -> Result<SocketAddr, String> {
    let host_name = match kind {
        TUNNEL_SSH => ROW_HOSTS[0],
        TUNNEL_SMTP => ROW_HOSTS[1],
        _ => ROW_HOSTS[2],
    };
    let host = moqui_core::context::conf_env::setting_or_property(host_name);
    let ip = match host.trim() {
        "" => std::net::IpAddr::from([0, 0, 0, 0]),
        host => host
            .parse()
            .map_err(|_| format!("{host_name} {host} is not an IP address"))?,
    };
    Ok(SocketAddr::new(ip, port))
}

/// How often the rows are read again with no change said on this node (another member of a cluster, a row written
/// by hand).
const ROWS_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// The `EdgePort` rows' listeners (plans/archive/Edge-Node2.md §4.10 Ports, E16), until the listeners stop: read at start,
/// again within a second of a change on this node (`moqui_core::edge::ports::changed`, and once more two seconds
/// after, for the change's commit), when the host table's active pairings change, when a host the ports listen on
/// changes (`edge@ssh-tunnel-host`, `edge@smtp-tunnel-host`, `edge@xmpp-host`, which apply while the server runs), and
/// every [`ROWS_EVERY`]. A row's port listens while the row is there and its pairing is active, and goes down that
/// pairing's link only; a row removed or changed, or its pairing revoked, closes its listener and its connections (the
/// row stays, for a re-pair), and a port whose host changed binds again on the new one.
/// A port that does not bind is logged and tried again at the next read; what each does is reported for
/// `get#EdgePorts`.
pub(crate) fn watch_rows(
    server: &Arc<EdgeServer>,
    guard: Arc<crate::guard::Guard>,
    factory: Weak<ExecutionContextFactory>,
) {
    let server = Arc::clone(server);
    tokio::spawn(async move {
        let mut running: HashMap<u16, RowPort> = HashMap::new();
        let mut states: BTreeMap<u16, PortState> = BTreeMap::new();
        let mut seen = None;
        let mut last_active: Vec<String> = Vec::new();
        let mut last_hosts = row_hosts();
        let mut again: Option<std::time::Instant> = None;
        let mut read_at: Option<std::time::Instant> = None;
        let mut failing = false;
        let mut shutdown = server.shutdown();
        loop {
            let Some(strong) = factory.upgrade() else { return };
            let generation = moqui_core::edge::ports::generation(&strong);
            drop(strong);
            let now = std::time::Instant::now();
            // the host table's active pairings, which pairing, revoking and unpairing load again
            let active = server.hosts.active();
            let hosts = row_hosts();
            let due = seen != Some(generation)
                || active != last_active
                || hosts != last_hosts
                || again.is_some_and(|at| now >= at)
                || read_at.is_none_or(|at| now.duration_since(at) >= ROWS_EVERY);
            if due {
                last_hosts = hosts;
                again = (seen.is_some() && seen != Some(generation)).then(|| now + std::time::Duration::from_secs(2));
                seen = Some(generation);
                read_at = Some(now);
                last_active.clone_from(&active);
                let read = crate::worker::on_pool_without_authz(&factory, |factory| {
                    let facade = factory
                        .entity()
                        .ok_or_else(|| moqui_core::context::Error::new("no entity facade"))?;
                    Ok(moqui_core::edge::ports::list(&facade, None)?)
                })
                .await;
                match read {
                    Ok(rows) => {
                        failing = false;
                        reconcile(&server, &guard, &factory, rows, &active, &mut running, &mut states);
                        if let Some(factory) = factory.upgrade() {
                            moqui_core::edge::ports::set_states(&factory, states.clone());
                        }
                    }
                    Err(err) if !failing => {
                        failing = true;
                        tracing::error!(
                            "Edge ports: the rows were not read, the listeners stay: {}",
                            err.message()
                        );
                    }
                    Err(_) => {}
                }
            }
            tokio::select! {
                () = tokio::time::sleep(std::time::Duration::from_secs(1)) => {}
                _ = shutdown.wait_for(|stopped| *stopped) => return,
            }
        }
    });
}

/// A row's port while it listens: its row, the address its host gave it, and its stop, which closes it and its
/// connections when it drops.
type RowPort = (EdgePort, SocketAddr, tokio::sync::watch::Sender<bool>);

/// Open and close the row listeners to match `rows`, keeping what each does in `states`.
fn reconcile(
    server: &Arc<EdgeServer>,
    guard: &Arc<crate::guard::Guard>,
    factory: &Weak<ExecutionContextFactory>,
    rows: Vec<EdgePort>,
    active: &[String],
    running: &mut HashMap<u16, RowPort>,
    states: &mut BTreeMap<u16, PortState>,
) {
    // a revoked pairing's rows stay, for a re-pair, but take no connection
    let (rows, idle): (Vec<EdgePort>, Vec<EdgePort>) =
        rows.into_iter().partition(|row| active.contains(&row.paired_node_id));
    running.retain(|port, (row, bound, _)| {
        if !rows.contains(row) {
            tracing::info!(
                "Edge port {port} ({}, local node {}) is closed",
                row.tunnel_kind,
                row.paired_node_id
            );
            return false;
        }
        // its host changed while the server runs: it binds again on the new one below
        let now = row_kind(&row.tunnel_kind).map(|kind| row_bind(kind, *port));
        let same = matches!(now, Some(Ok(now)) if now == *bound);
        if !same {
            tracing::info!(
                "Edge port {port} ({}, local node {}) is closed to bind again: its host changed",
                row.tunnel_kind,
                row.paired_node_id
            );
        }
        same
    });
    states.retain(|port, _| rows.iter().any(|row| row.port == *port));
    for row in idle {
        let error = format!("local node {} is not an active pairing", row.paired_node_id);
        states.insert(
            row.port,
            PortState {
                listening: false,
                error,
            },
        );
    }
    // an SMTP port is a front node's alone (plans/archive/Edge-Node2.md §4.7): a node with the edge set takes mail itself
    let front_only = server.config().front && !server.config().edge;
    for row in rows {
        if running.contains_key(&row.port) {
            continue;
        }
        let started = row_kind(&row.tunnel_kind)
            .ok_or_else(|| format!("{} is not a tunnel kind", row.tunnel_kind))
            .and_then(|kind| {
                if kind == TUNNEL_SMTP && !front_only {
                    return Err("an smtp port is a front node's (instance@node-role front)".to_string());
                }
                Ok((kind, row_bind(kind, row.port)?))
            })
            .and_then(|(kind, bind)| {
                let max = match kind {
                    TUNNEL_SSH => server.config().max_ssh_tunnels.max(1),
                    TUNNEL_SMTP => MAX_SMTP_TUNNELS,
                    _ => MAX_XMPP_TUNNELS,
                };
                let (stop, stopped) = tokio::sync::watch::channel(false);
                let port = TunnelPort {
                    kind,
                    bind,
                    route: PortRoute::Pairing(Arc::from(row.paired_node_id.as_str())),
                    slots: port_slots(max),
                };
                let address = listen(
                    server,
                    port,
                    Arc::clone(guard),
                    factory.clone(),
                    PortStop::both(stopped),
                )?;
                Ok((bind, address, stop))
            });
        match started {
            Ok((bind, address, stop)) => {
                tracing::info!(
                    "Edge port {address} ({}) goes to local node {}",
                    row.tunnel_kind,
                    row.paired_node_id
                );
                states.insert(
                    row.port,
                    PortState {
                        listening: true,
                        error: String::new(),
                    },
                );
                running.insert(row.port, (row, bind, stop));
            }
            Err(error) => {
                if states.get(&row.port).is_none_or(|state| state.error != error) {
                    tracing::error!("Edge port {} does not listen: {error}", row.port);
                }
                states.insert(
                    row.port,
                    PortState {
                        listening: false,
                        error,
                    },
                );
            }
        }
    }
}

/// On an all-in-one node with its own XMPP server (`xmpp-server@enabled` true, with its domain), the property of the
/// server's own XMPP listener that `bind` would take: `xmpp-server@port` or `xmpp-server@tls-port` on the same port and an
/// overlapping host. The paired node's XMPP domain gets tunnel ports of its own (plans/archive/Edge-Node.md §10), so such
/// a tunnel port is skipped, logged. By the running conf `property` reads (the listener registry's pass, so a change of
/// the server's own XMPP settings while it runs moves the tunnel ports in the same pass, plans/archive/Runtime-Config.md RC8).
pub(crate) fn own_xmpp_clash(property: &dyn Fn(&str) -> String, bind: SocketAddr) -> Option<&'static str> {
    moqui_core::comms::xmpp_domain_by(property)?;
    let shared_host = property("xmpp-server@host");
    [
        ("xmpp-server@port", "xmpp-server@host"),
        ("xmpp-server@tls-port", "xmpp-server@tls-host"),
    ]
    .into_iter()
    .find(|(port_name, host_name)| {
        let Ok(port) = property(port_name).parse::<u16>() else {
            return false;
        };
        let host = Some(property(host_name))
            .filter(|host| !host.is_empty())
            .unwrap_or_else(|| shared_host.clone());
        same_listener(bind, port, &host)
    })
    .map(|(port_name, _)| port_name)
}

/// Whether a listener on `bind` and one on `port` of `host` (an IP, a name, or empty for every address) would take the
/// same port: the ports are equal, and the hosts are equal or one is every address. A host name is taken to overlap,
/// as it is not resolved here.
fn same_listener(bind: SocketAddr, port: u16, host: &str) -> bool {
    if bind.port() != port || port == 0 {
        return false;
    }
    match host.trim().parse::<std::net::IpAddr>() {
        Ok(ip) => ip.is_unspecified() || bind.ip().is_unspecified() || ip == bind.ip(),
        Err(_) => true,
    }
}

/// Waits until the listeners stop or, with `stop`, until it turns true or its sender drops: a row's port's row gone, or
/// the closing of the listener a connection came over (plans/archive/Runtime-Config.md §8.3).
pub(super) async fn stopped(
    mut shutdown: tokio::sync::watch::Receiver<bool>,
    stop: Option<tokio::sync::watch::Receiver<bool>>,
) {
    match stop {
        Some(mut stop) => {
            tokio::select! {
                _ = shutdown.wait_for(|stopped| *stopped) => {}
                _ = stop.wait_for(|stopped| *stopped) => {}
            }
        }
        None => {
            let _ = shutdown.wait_for(|stopped| *stopped).await;
        }
    }
}

/// What stops a tunnel port (plans/archive/Runtime-Config.md RC8): its accept loop when `accept` turns true (or the listeners
/// stop), its connections when `connections` does; with `held`, what counts them while they last, for a stop that
/// waits for them (a conf port's, which the listener registry drains).
pub(crate) struct PortStop {
    pub(crate) accept: tokio::sync::watch::Receiver<bool>,
    pub(crate) connections: tokio::sync::watch::Receiver<bool>,
    pub(crate) held: Option<Arc<crate::held::Held>>,
}

impl PortStop {
    /// One signal for the loop and its connections: an `EdgePort` row's port, closed at once with its row.
    fn both(stop: tokio::sync::watch::Receiver<bool>) -> Self {
        Self {
            accept: stop.clone(),
            connections: stop,
            held: None,
        }
    }
}

/// Listen on `port`'s address and pipe each connection down a linked node's tunnel of its kind, until the listeners
/// stop or `stop` says so. `guard`, the web protection, admits each connection first (its deny and exempt rules, bans
/// and per-client limit), and refuses it once its node is known when that node banned the client ([`banned_by_node`]).
/// The node is the port's route's: the one active pairing, the pairing whose XMPP domain the connection names (what was
/// read for it goes first, then both ways; an all-in-one node's own domain is served by its own XMPP server), or the
/// row's pairing. The bound address, or why it did not bind. Called within a runtime, whose task it spawns.
pub(crate) fn listen(
    server: &Arc<EdgeServer>,
    port: TunnelPort,
    guard: Arc<crate::guard::Guard>,
    factory: Weak<ExecutionContextFactory>,
    stop: PortStop,
) -> Result<SocketAddr, String> {
    let listener = bind_port(port.bind)
        .map_err(|err| format!("the edge {} tunnel could not bind {}: {err}", port.kind, port.bind))?;
    Ok(serve_port(server, listener, port, guard, factory, stop))
}

/// Bind a tunnel port's address, within a runtime.
pub(crate) fn bind_port(bind: SocketAddr) -> std::io::Result<tokio::net::TcpListener> {
    std::net::TcpListener::bind(bind)
        .and_then(|listener| listener.set_nonblocking(true).map(|()| listener))
        .and_then(tokio::net::TcpListener::from_std)
}

/// [`listen`] on `listener`, bound already to `port`'s address: the address it is bound to.
pub(crate) fn serve_port(
    server: &Arc<EdgeServer>,
    listener: tokio::net::TcpListener,
    port: TunnelPort,
    guard: Arc<crate::guard::Guard>,
    factory: Weak<ExecutionContextFactory>,
    stop: PortStop,
) -> SocketAddr {
    let TunnelPort {
        kind,
        bind,
        route,
        slots,
    } = port;
    let address = listener.local_addr().unwrap_or(bind);
    let server = Arc::clone(server);
    let PortStop {
        accept,
        connections,
        held,
    } = stop;
    let looping = held.as_ref().map(|held| held.hold_loop());
    tokio::spawn(async move {
        let ended = stopped(server.shutdown(), Some(accept));
        tokio::pin!(ended);
        loop {
            let accepted = tokio::select! {
                accepted = listener.accept() => accepted,
                () = &mut ended => break,
            };
            let (stream, remote) = match accepted {
                Ok(pair) => pair,
                Err(err) => {
                    // as out of file descriptors: wait rather than spin on the error
                    tracing::debug!("Edge {kind} tunnel: accept failed: {err}");
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    continue;
                }
            };
            let Some(admitted) = guard.admit(remote.ip()) else {
                tracing::debug!("Edge {kind} tunnel: web protection refused {remote}");
                continue;
            };
            // a trusted proxy (a TCP load balancer) in front stands for all of its clients
            let slot = if guard.trusts(remote.ip()) {
                slots.take_proxied(remote.ip())
            } else {
                slots.take(remote.ip())
            };
            let slot = match slot {
                Ok(slot) => slot,
                Err(SlotRefused::Full) => {
                    tracing::warn!("Edge {kind} tunnel: its most at once are open already; {remote} is closed");
                    continue;
                }
                Err(SlotRefused::Source) => {
                    tracing::debug!("Edge {kind} tunnel: {remote} has its share open already and is closed");
                    continue;
                }
            };
            let (server, route, factory) = (Arc::clone(&server), route.clone(), factory.clone());
            let (stop, hold) = (connections.clone(), held.as_ref().map(|held| held.hold_connection()));
            let guard = Arc::clone(&guard);
            tokio::spawn(async move {
                let _hold = hold;
                let port = Port {
                    server: &server,
                    guard: &guard,
                    kind,
                    route: &route,
                    factory: &factory,
                };
                port.connection(stream, remote, Some(stop)).await;
                drop((slot, admitted));
            });
        }
        // the port goes before the loop says it has
        drop(listener);
        drop(looping);
    });
    address
}

/// How long a client has to name its XMPP domain on a port of every domain.
const DOMAIN_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// A ban the node told this edge node of (shared bans, plans/archive/Edge-Node2.md §4.3) refuses its client's connections to
/// that node's tunnel ports as it refuses its requests to the node's hosts: why, when `client` is banned for `node`.
pub(crate) fn banned_by_node(guard: &crate::guard::Guard, node: &str, client: std::net::IpAddr) -> Option<String> {
    guard
        .banned_for(node, client)
        .then(|| format!("local node {node} banned the client"))
}

/// What a tunnel port's connection needs of its listener.
struct Port<'a> {
    server: &'a Arc<EdgeServer>,
    guard: &'a crate::guard::Guard,
    kind: &'static str,
    route: &'a PortRoute,
    factory: &'a Weak<ExecutionContextFactory>,
}

impl Port<'_> {
    /// One connection of the port, to its node by its route, until either end closes. A client the node banned is
    /// refused once the node is known ([`banned_by_node`]).
    async fn connection(
        &self,
        mut stream: TcpStream,
        remote: SocketAddr,
        stop: Option<tokio::sync::watch::Receiver<bool>>,
    ) {
        let Self {
            server,
            guard,
            kind,
            route,
            factory,
        } = *self;
        let refused = |why: String| {
            server.count("moqui.edgelink.refused", kind);
            tracing::info!("Edge {kind} tunnel from {remote} refused: {why}");
        };
        let mut first = Vec::new();
        let node = match route {
            PortRoute::OnlyPairing => only_pairing(server),
            PortRoute::Pairing(node) => Ok(node.to_string()),
            PortRoute::ByDomain => {
                let direct = kind == TUNNEL_XMPPS;
                let domain =
                    match tokio::time::timeout(DOMAIN_WAIT, super::xmpp_domain::sniff(&mut stream, direct)).await {
                        Ok(Ok((domain, seen))) => {
                            first = seen;
                            domain
                        }
                        Ok(Err(err)) => return refused(format!("its start did not read: {err}")),
                        Err(_) => return refused("it named no XMPP domain in time".to_string()),
                    };
                match route_xmpp(server, factory, domain.as_deref(), direct, false) {
                    XmppRoute::Pairing(node) => Ok(node),
                    XmppRoute::Own => {
                        // an all-in-one node's own domain on its tunnel port: its own XMPP server takes it
                        let stream = super::xmpp_domain::Prefixed::new(first, stream);
                        let taken = factory
                            .upgrade()
                            .is_some_and(|factory| crate::xmpp::serve_tunneled(&factory, stream, remote, direct));
                        if !taken {
                            refused("this node's own XMPP server did not take it".to_string());
                        }
                        return;
                    }
                    XmppRoute::Refused(why) => Err(why),
                }
            }
        };
        let node = match node {
            Ok(node) => node,
            Err(why) => return refused(why),
        };
        if let Some(why) = banned_by_node(guard, &node, remote.ip()) {
            return refused(why);
        }
        let Some(_active) = server.opened(&node, kind) else {
            return;
        };
        let mut tunnel = match open(server, &node, None, kind, remote).await {
            Ok(tunnel) => tunnel,
            Err(err) => return refused(err),
        };
        // SMTP: the client's address first, which the member's SMTP listener reads only off its own link
        if kind == TUNNEL_SMTP {
            let local = stream
                .local_addr()
                .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 0)));
            first = [crate::proxy_header::v2(remote, local), first].concat();
        }
        if !first.is_empty() && (tunnel.write_all(&first).await.is_err() || tunnel.flush().await.is_err()) {
            return;
        }
        let _ = stream.set_nodelay(true);
        pipe(stopped(server.shutdown(), stop), &mut stream, &mut tunnel).await;
    }
}

/// On an all-in-one node, a connection to its own XMPP port that names a pairing's XMPP domain (plans/archive/Edge-Node2.md
/// §4.1, E16): down that pairing's link, with what was read for the domain first. One pair of ports then serves every
/// domain. False when no pairing has the domain (or the edge link does not run), so the server's own takes it. Web
/// protection admits the client for as long as it is piped, and a client the node banned is refused, as at a tunnel
/// port ([`serve_port`]). The pipe
/// ends when the listeners stop or `stop` turns true: the XMPP server's node stopping, which waits for it
/// (plans/archive/Runtime-Config.md RC8).
pub(crate) async fn xmpp_to_pairing(
    factory: &Weak<ExecutionContextFactory>,
    stream: &mut Option<TcpStream>,
    remote: SocketAddr,
    domain: Option<&str>,
    first: &[u8],
    direct: bool,
    stop: tokio::sync::watch::Receiver<bool>,
) -> bool {
    let Some(server) = super::hook::edge_server() else {
        return false;
    };
    let kind = if direct { TUNNEL_XMPPS } else { TUNNEL_XMPP };
    let XmppRoute::Pairing(node) = route_xmpp(&server, factory, domain, direct, true) else {
        return false;
    };
    let Some(mut client) = stream.take() else {
        return false;
    };
    let refused = |why: &str| {
        server.count("moqui.edgelink.refused", kind);
        tracing::info!("XMPP connection from {remote} for local node {node} refused: {why}");
    };
    let guard = factory.upgrade().and_then(|strong| {
        let guard = crate::guard::of(&strong);
        crate::worker::release(strong);
        guard
    });
    let Some(guard) = guard else {
        refused("the server is stopping");
        return true;
    };
    let Some(_admitted) = guard.admit(remote.ip()) else {
        refused("web protection does not admit the client");
        return true;
    };
    if let Some(why) = banned_by_node(&guard, &node, remote.ip()) {
        refused(&why);
        return true;
    }
    let Some(_active) = server.opened(&node, kind) else {
        return true;
    };
    let mut tunnel = match open(&server, &node, None, kind, remote).await {
        Ok(tunnel) => tunnel,
        Err(err) => {
            refused(&err.to_string());
            return true;
        }
    };
    if tunnel.write_all(first).await.is_err() || tunnel.flush().await.is_err() {
        return true;
    }
    let _ = client.set_nodelay(true);
    pipe(stopped(server.shutdown(), Some(stop)), &mut client, &mut tunnel).await;
    true
}

#[cfg(test)]
#[path = "tunnel_tests.rs"]
mod tests;
