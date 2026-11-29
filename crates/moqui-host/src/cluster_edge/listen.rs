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

//! The cluster listener (plans/archive/Cluster.md), on the host's runtime (`crate::edge::handle`): TLS with the shared
//! cluster certificate, which the client must present too, then by ALPN gRPC on HTTP/2 (`moqui.cluster.v1.Cluster`,
//! in a build with `grpc` and unless `moqui_conf__cluster_member__protocol=rest`) or `POST /cluster/{topic}` on HTTP/1.1. Every message is
//! applied through [`super::apply_topic`] on a blocking thread.
//!
//! Limits: [`MAX_CONNECTIONS`] at once, at most [`PER_SOURCE`] of them from one source (an IPv6 /64 is one), so one
//! host cannot hold every slot before its handshake (one more is closed, and its sender tries again). The addresses of
//! the `ClusterMember` rows ([`Members`], read every [`MEMBERS_EVERY`]) have [`MAX_CONNECTIONS`] slots of their own
//! besides, with no share, so connections from elsewhere cannot keep a member's posts out
//! (plans/archive/High-Level-Review.md HL-032). Mutual TLS still decides who is served. The TLS handshake in
//! [`super::CLIENT_IO`], before which the peer is not known; then, from a peer that holds the cluster certificate, a
//! request head within [`super::CONNECTION_IDLE`] of the last exchange on HTTP/1.1, and on HTTP/2 a connection with no
//! request for that long is closed (GOAWAY). HTTP/2 PINGs find a peer that went away.

use std::collections::HashSet;
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use hyper::body::Incoming;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use moqui_core::context::ExecutionContextFactory;
use moqui_lib::source_guard::{SlotRefused, SourceSlot, SourceSlots};
use tokio::sync::watch;

use super::{HostError, Protocol, BODY_LIMIT, CLIENT_IO, CONNECTION_IDLE, HEADER_LIMIT};
use crate::http::Activity;

/// Connections served at once; one more is closed, and the peer's post tries again.
pub(super) const MAX_CONNECTIONS: usize = 64;
/// Of [`MAX_CONNECTIONS`], those one source may hold.
pub(super) const PER_SOURCE: usize = 8;
/// How often the members' addresses are read again.
const MEMBERS_EVERY: Duration = Duration::from_secs(30);

/// The addresses of the cluster's members, canonical: their connections take the members' own slots.
pub(super) type Members = Arc<RwLock<HashSet<IpAddr>>>;
/// HTTP/2 streams open at once on one connection.
const MAX_STREAMS: u32 = 64;
/// HTTP/2 PINGs this often find a peer that went away; one not answered in [`PING_TIMEOUT`] closes the connection.
const PING_EVERY: Duration = Duration::from_secs(15);
const PING_TIMEOUT: Duration = Duration::from_secs(10);
/// How often an HTTP/2 connection checks whether it has been idle for [`CONNECTION_IDLE`].
const IDLE_CHECK: Duration = Duration::from_secs(5);
/// How long a stop waits for the open connections to finish.
const STOP_WAIT: Duration = Duration::from_secs(5);

/// Applies one topic message from a peer and answers its HTTP status: [`super::apply_topic`] on the factory, or a
/// test's stand-in.
pub(super) type Apply = Arc<dyn Fn(&str, &[u8]) -> u16 + Send + Sync>;

/// Serve the cluster port on `listener`, which the listener registry bound (its address read from the running conf,
/// plans/archive/Runtime-Config.md §3.5). Call after [`moqui_core::cluster::start`] so the member row exists.
///
/// # Errors
///
/// When the cluster material or a cluster property is not usable.
pub(crate) fn listen(
    factory: Arc<ExecutionContextFactory>,
    posts: Arc<Mutex<Vec<String>>>,
    listener: std::net::TcpListener,
) -> Result<ClusterEdge, HostError> {
    let material = super::load_material()?;
    let config = super::server_config(&material)?;
    let protocol = super::protocol()?;
    let members = Members::default();
    let weak = Arc::downgrade(&factory);
    let apply: Apply = Arc::new(move |topic, body| super::apply_topic(&factory, &posts, topic, body));
    let edge = serve(listener, config, protocol, apply, Arc::clone(&members))?;
    // read for as long as this bind serves: one that stops ends it, so a port opened and closed while the server runs
    // leaves no reader behind
    crate::edge::handle().spawn(refresh_members(weak, members, edge.stop.subscribe()));
    Ok(edge)
}

/// Read the members' addresses now and every [`MEMBERS_EVERY`], while the factory runs and the listener serves.
async fn refresh_members(
    factory: std::sync::Weak<ExecutionContextFactory>,
    members: Members,
    mut stopped: watch::Receiver<bool>,
) {
    let mut every = tokio::time::interval(MEMBERS_EVERY);
    loop {
        tokio::select! {
            () = stop_asked(&mut stopped) => return,
            _ = every.tick() => {}
        }
        let factory = factory.clone();
        let read =
            tokio::task::spawn_blocking(move || factory.upgrade().map(|factory| super::member_addresses(&factory)))
                .await;
        match read {
            Ok(Some(Ok(addresses))) => *moqui_lib::sync::write(&members) = addresses,
            Ok(Some(Err(err))) => tracing::warn!("the cluster listener could not read its members' addresses: {err}"),
            Ok(None) | Err(_) => return,
        }
    }
}

/// Bind `bind` and serve the cluster port with `config` (its ALPN set here for `protocol`), each message through
/// `apply`.
#[cfg(test)]
pub(super) fn listen_with(
    bind: SocketAddr,
    config: rustls::ServerConfig,
    protocol: Protocol,
    apply: Apply,
    members: Members,
) -> Result<ClusterEdge, HostError> {
    let listener =
        std::net::TcpListener::bind(bind).map_err(|err| HostError::new(format!("could not bind {bind}: {err}")))?;
    serve(listener, config, protocol, apply, members)
}

/// Serve the cluster port on `listener` with `config` (its ALPN set here for `protocol`), each message through `apply`.
fn serve(
    listener: std::net::TcpListener,
    mut config: rustls::ServerConfig,
    protocol: Protocol,
    apply: Apply,
    members: Members,
) -> Result<ClusterEdge, HostError> {
    config.alpn_protocols = super::alpn_protocols(protocol);
    let address = listener
        .local_addr()
        .map_err(|err| HostError::new(format!("cluster listener has no address: {err}")))?;
    listener
        .set_nonblocking(true)
        .map_err(|err| HostError::new(format!("cluster listener on {address}: {err}")))?;
    let (stop, stopped) = watch::channel(false);
    let app = Arc::new(App {
        #[cfg(feature = "grpc")]
        grpc: super::grpc::Server::new(Arc::clone(&apply)),
        apply,
    });
    // each dropped by the loop as a signal: `released` once it has let go of its port, `ended` once it has ended
    // (or panicked, or was aborted)
    let (released_tx, released) = std::sync::mpsc::sync_channel(0);
    let (ended_tx, ended) = std::sync::mpsc::sync_channel(0);
    let task = crate::edge::handle().spawn(async move {
        let _ended = ended_tx;
        accept_loop(listener, Arc::new(config), app, members, stopped, released_tx).await;
    });
    Ok(ClusterEdge {
        address,
        stop,
        task: Some(task),
        released,
        ended,
    })
}

/// The running listener. Its stop begins with [`ClusterEdge::begin_stop`]: it stops accepting, lets its port go, and
/// lets the open connections finish for up to [`STOP_WAIT`]. Dropping it begins the stop, if nothing did, and waits
/// for that.
pub(crate) struct ClusterEdge {
    address: SocketAddr,
    stop: watch::Sender<bool>,
    task: Option<tokio::task::JoinHandle<()>>,
    /// Disconnected once the accept loop has let go of its port.
    released: std::sync::mpsc::Receiver<()>,
    /// Disconnected once the accept loop has ended.
    ended: std::sync::mpsc::Receiver<()>,
}

impl ClusterEdge {
    pub(crate) fn address(&self) -> SocketAddr {
        self.address
    }

    /// Stop accepting, let the port go, and let the open connections finish for up to [`STOP_WAIT`]; never waits.
    pub(crate) fn begin_stop(&self) {
        let _ = self.stop.send(true);
    }

    /// Stop at once: the accept loop and every connection it serves end now.
    pub(crate) fn end_now(&self) {
        let _ = self.stop.send(true);
        if let Some(task) = &self.task {
            task.abort();
        }
    }

    /// Wait up to `wait`, its stop begun, until its port is let go; false when it was not by then.
    pub(crate) fn released(&self, wait: Duration) -> bool {
        signalled(&self.released, wait)
    }

    /// Wait up to `wait`, its stop begun, until the accept loop and its connections have ended; false when they had
    /// not by then.
    pub(crate) fn finished(&self, wait: Duration) -> bool {
        signalled(&self.ended, wait)
    }
}

/// Whether the loop dropped the sender of `signal` within `wait`.
fn signalled(signal: &std::sync::mpsc::Receiver<()>, wait: Duration) -> bool {
    !matches!(
        signal.recv_timeout(wait),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    )
}

impl Drop for ClusterEdge {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        let Some(task) = self.task.take() else {
            return;
        };
        let waited = crate::edge::block_on(async move { tokio::time::timeout(STOP_WAIT + STOP_WAIT, task).await });
        match waited {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(err))) if err.is_panic() => tracing::error!("the cluster listener panicked"),
            Ok(Ok(Err(_))) => {}
            Ok(Err(_)) => tracing::warn!("the cluster listener did not stop in time"),
            Err(err) => tracing::warn!("the cluster listener's stop could not be waited for: {err}"),
        }
    }
}

/// What each connection serves with.
struct App {
    apply: Apply,
    /// The gRPC `Cluster` service, for a connection that chose h2.
    #[cfg(feature = "grpc")]
    grpc: super::grpc::Server,
}

/// Accept until told to stop; then let the port go (dropping `released`) and wait up to [`STOP_WAIT`] for the open
/// connections.
async fn accept_loop(
    listener: std::net::TcpListener,
    config: Arc<rustls::ServerConfig>,
    app: Arc<App>,
    members: Members,
    mut stopped: watch::Receiver<bool>,
    released: std::sync::mpsc::SyncSender<()>,
) {
    let listener = match tokio::net::TcpListener::from_std(listener) {
        Ok(listener) => listener,
        Err(err) => {
            tracing::error!("the cluster listener could not start: {err}");
            return;
        }
    };
    let acceptor = tokio_rustls::TlsAcceptor::from(config);
    let slots = SourceSlots::new(MAX_CONNECTIONS, PER_SOURCE);
    let member_slots = SourceSlots::new(MAX_CONNECTIONS, 0);
    let mut connections = tokio::task::JoinSet::new();
    loop {
        let accepted = tokio::select! {
            () = stop_asked(&mut stopped) => break,
            accepted = listener.accept() => accepted,
        };
        while connections.try_join_next().is_some() {}
        let (stream, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(err) => {
                tracing::warn!(error = %err, "cluster accept failed");
                tokio::time::sleep(Duration::from_millis(20)).await;
                continue;
            }
        };
        let Some(permit) = admit(&slots, &member_slots, &members, peer.ip()) else {
            continue;
        };
        let (acceptor, app, stopped) = (acceptor.clone(), Arc::clone(&app), stopped.clone());
        connections.spawn(async move {
            serve_connection(stream, acceptor, app, stopped).await;
            drop(permit);
        });
    }
    drop(listener);
    drop(released);
    // the open connections were told to stop: HTTP/1.1 after its exchange, HTTP/2 with a GOAWAY
    let finished = tokio::time::timeout(STOP_WAIT, async { while connections.join_next().await.is_some() {} }).await;
    if finished.is_err() {
        tracing::debug!("cluster connections still open at stop were closed");
    }
}

async fn serve_connection(
    stream: tokio::net::TcpStream,
    acceptor: tokio_rustls::TlsAcceptor,
    app: Arc<App>,
    stopped: watch::Receiver<bool>,
) {
    let _ = stream.set_nodelay(true);
    let tls = match tokio::time::timeout(CLIENT_IO, acceptor.accept(stream)).await {
        Ok(Ok(tls)) => tls,
        Ok(Err(err)) => {
            tracing::debug!(error = %err, "cluster TLS handshake failed");
            return;
        }
        Err(_) => {
            tracing::debug!("a cluster connection did not finish its TLS handshake in time");
            return;
        }
    };
    let h2 = tls.get_ref().1.alpn_protocol() == Some(b"h2".as_slice());
    let activity = Arc::new(Activity::new());
    let service = {
        let activity = Arc::clone(&activity);
        hyper::service::service_fn(move |request: http::Request<Incoming>| {
            let (app, activity) = (Arc::clone(&app), Arc::clone(&activity));
            activity.started();
            async move {
                let answer = answer(&app, request).await;
                activity.ended();
                Ok::<_, Infallible>(answer)
            }
        })
    };
    let io = TokioIo::new(tls);
    if h2 {
        let mut builder = hyper::server::conn::http2::Builder::new(TokioExecutor::new());
        builder
            .timer(TokioTimer::new())
            .keep_alive_interval(PING_EVERY)
            .keep_alive_timeout(PING_TIMEOUT)
            .max_concurrent_streams(MAX_STREAMS)
            .max_header_list_size(u32::try_from(HEADER_LIMIT).unwrap_or(u32::MAX));
        let connection = builder.serve_connection(io, service);
        run_h2(connection, &activity, stopped).await;
    } else {
        let mut builder = hyper::server::conn::http1::Builder::new();
        builder
            .timer(TokioTimer::new())
            // also how long a kept-alive connection may wait for its next request
            .header_read_timeout(CONNECTION_IDLE)
            .max_buf_size(HEADER_LIMIT);
        let connection = builder.serve_connection(io, service);
        run_http1(connection, stopped).await;
    }
}

async fn run_http1<S>(
    connection: hyper::server::conn::http1::Connection<
        TokioIo<tokio_rustls::server::TlsStream<tokio::net::TcpStream>>,
        S,
    >,
    mut stopped: watch::Receiver<bool>,
) where
    S: hyper::service::HttpService<Incoming, ResBody = axum::body::Body>,
    S::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let mut connection = std::pin::pin!(connection);
    tokio::select! {
        result = connection.as_mut() => {
            if let Err(err) = result {
                tracing::debug!("cluster connection ended: {err}");
            }
        }
        () = stop_asked(&mut stopped) => {
            connection.as_mut().graceful_shutdown();
            let _ = connection.await;
        }
    }
}

async fn run_h2<S>(
    connection: hyper::server::conn::http2::Connection<
        TokioIo<tokio_rustls::server::TlsStream<tokio::net::TcpStream>>,
        S,
        TokioExecutor,
    >,
    activity: &Activity,
    mut stopped: watch::Receiver<bool>,
) where
    S: hyper::service::HttpService<Incoming, ResBody = axum::body::Body>,
    S::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    S::Future: Send + 'static,
{
    let mut connection = std::pin::pin!(connection);
    let mut check = tokio::time::interval(IDLE_CHECK);
    let mut closing = false;
    loop {
        tokio::select! {
            result = connection.as_mut() => {
                if let Err(err) = result {
                    tracing::debug!("cluster connection ended: {err}");
                }
                return;
            }
            () = stop_asked(&mut stopped), if !closing => {
                closing = true;
                connection.as_mut().graceful_shutdown();
            }
            _ = check.tick(), if !closing => {
                if activity.idle_for() >= CONNECTION_IDLE {
                    closing = true;
                    connection.as_mut().graceful_shutdown();
                }
            }
        }
    }
}

/// A slot for a connection from `ip`: a member's own, else one of the shared slots within its source's share. None,
/// logged, when there is none.
fn admit(slots: &SourceSlots, member_slots: &SourceSlots, members: &Members, ip: IpAddr) -> Option<SourceSlot> {
    if moqui_lib::sync::read(members).contains(&ip.to_canonical()) {
        if let Ok(slot) = member_slots.take(ip) {
            return Some(slot);
        }
    }
    match slots.take(ip) {
        Ok(slot) => Some(slot),
        Err(SlotRefused::Full) => {
            tracing::warn!("cluster listener is at {MAX_CONNECTIONS} connections; one from {ip} was closed");
            None
        }
        Err(SlotRefused::Source) => {
            tracing::warn!("cluster listener has {PER_SOURCE} connections from {ip}'s source; one more was closed");
            None
        }
    }
}

/// Resolves once the listener is told to stop (or is gone).
async fn stop_asked(stopped: &mut watch::Receiver<bool>) {
    let _ = stopped.wait_for(|stop| *stop).await;
}

/// One request: a gRPC call of the `Cluster` service, or `POST /cluster/{topic}`.
async fn answer(app: &App, request: http::Request<Incoming>) -> http::Response<axum::body::Body> {
    #[cfg(feature = "grpc")]
    if super::grpc::is_call(&request) {
        return app.grpc.call(request).await;
    }
    let Some(topic) = super::cluster_topic(request.method().as_str(), request.uri().path()).map(str::to_string) else {
        return status(404);
    };
    let declared = request
        .headers()
        .get(http::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    if declared.is_some_and(|length| length > BODY_LIMIT) {
        return status(413);
    }
    let read = axum::body::to_bytes(axum::body::Body::new(request.into_body()), BODY_LIMIT.saturating_add(1));
    let body = match tokio::time::timeout(CLIENT_IO, read).await {
        Ok(Ok(body)) if body.len() <= BODY_LIMIT => body,
        Ok(_) => return status(413),
        Err(_) => return status(400),
    };
    let apply = Arc::clone(&app.apply);
    let code = tokio::task::spawn_blocking(move || apply(&topic, &body))
        .await
        .unwrap_or(500);
    // Applied is 200 with an empty body, not 204: a 204 carries no Content-Length, and a member built before gRPC
    // reads an answer by its Content-Length.
    status(if code == 204 { 200 } else { code })
}

fn status(code: u16) -> http::Response<axum::body::Body> {
    let mut response = http::Response::new(axum::body::Body::empty());
    *response.status_mut() = http::StatusCode::from_u16(code).unwrap_or(http::StatusCode::INTERNAL_SERVER_ERROR);
    response
}
