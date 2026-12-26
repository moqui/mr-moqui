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

//! The serve mode's listener and connections (plans/archive/Candle-Vulkan.md §6, RH2): HTTP/1.1 on hyper, over TLS when it has
//! a certificate, on a Tokio runtime of one thread (the engine's calls run on threads of their own).
//!
//! - **Connections** ([`Slots`]) are at most [`Limits::connections`] at once. A connection is *pending* until a request
//!   on it passes the key (or, with no keys, the loopback checks), and counted in its address's group ([`group_of`]).
//!   Evictions are made only when a new connection needs a slot: then one pending connection goes, of the group with
//!   the most pending, its oldest that has had [`Limits::pending_grace`] to send its request, or any of its own when
//!   its group holds more pending than its cap ([`Slots::victim`]: its share of the pool, at most half; half the pool
//!   for a group that showed a key), or, for a newcomer of a group that showed a key and is under its cap, one
//!   of a group that has not; when none may go the newcomer is answered 503 (closed, with TLS). Connections past their
//!   key are never evicted. So clients with no key, churning connections from fewer groups than the pool holds,
//!   cannot keep a keyed client out (nor can one behind its NAT or in its /64 take more than half the pool), and a
//!   keyed client's own burst of up to half the pool is not evicted, however many groups flood it. After each accept the connection reads the head it
//!   may have sent before the next is taken.
//! - **Time**: a pending connection's first request head within [`Limits::first_head_timeout`] (the TLS handshake
//!   included); each later head within [`Limits::header_timeout`] (hyper's, which also closes a keep-alive connection
//!   that long idle); a body within [`Limits::body_timeout`] (the routes'). A client that has taken none of an answer
//!   for [`Limits::write_stall`] is gone; a streamed answer's client has `write_stall` from the end of its call to take
//!   the rest ([`Body::Stream`]), however slowly it reads; either closes the connection, which stops its call.

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv6Addr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use bytes::Bytes;
use hyper::body::{Frame, SizeHint};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::sync::{mpsc, Notify, Semaphore};

use super::{lock, Limits, State};

/// The most bytes hyper buffers of a request's head.
const MAX_HEAD: usize = 64 * 1024;
/// How often a connection's [`Watch`] is looked at.
const WATCH_EVERY: Duration = Duration::from_millis(100);
/// The 503s to connections past the cap being written at once; past them a connection is closed unanswered.
const REFUSING: usize = 32;

/// The group a peer's connections are counted in: an IPv4 address; a NAT64 peer by the IPv4 address it carries (the
/// well-known 64:ff9b::/96 by its last 32 bits, the local-use 64:ff9b:1::/48 by its whole address, which its IPv4
/// address alone decides for the network's one prefix); an IPv6 address's /64 (what one host or one network is given),
/// so a host cannot pass for many by its own addresses; or a link-local IPv6 address itself (fe80::/10, where every
/// host shares the /64; an on-link host can make many such, which no grouping bounds).
fn group_of(peer: IpAddr) -> IpAddr {
    match peer.to_canonical() {
        IpAddr::V6(address) => {
            let segments = address.segments();
            let [a, b, c, d, ..] = segments;
            if segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                let [.., w, x, y, z] = address.octets();
                IpAddr::from([w, x, y, z])
            } else if a & 0xffc0 == 0xfe80 || segments[..3] == [0x64, 0xff9b, 1] {
                IpAddr::V6(address)
            } else {
                IpAddr::V6(Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0))
            }
        }
        address => address,
    }
}

/// A pending connection, in the order they came.
struct Pending {
    id: u64,
    group: IpAddr,
    since: Instant,
    evict: Arc<Evict>,
}

/// Set (and notified) when a pending connection is evicted for a newer one.
#[derive(Default)]
struct Evict {
    evicted: AtomicBool,
    notify: Notify,
}

#[derive(Default)]
struct SlotsInner {
    open: usize,
    pending: VecDeque<Pending>,
    /// The connections past their key, by group.
    admitted: HashMap<IpAddr, usize>,
}

/// The connections open, and those pending (see the module notes).
pub(super) struct Slots {
    limits: Limits,
    inner: Mutex<SlotsInner>,
    next: AtomicU64,
}

impl Slots {
    pub(super) fn new(limits: &Limits) -> Arc<Self> {
        Arc::new(Slots {
            limits: limits.clone(),
            inner: Mutex::new(SlotsInner::default()),
            next: AtomicU64::new(1),
        })
    }

    /// The pending connection to evict for a newcomer of `group`: of the group with the most pending connections, its
    /// oldest that may go. One may go once it has had [`Limits::pending_grace`] to send its request, or at once when
    /// its group holds more pending than its cap: its share of the pool pending connections can hold (the slots not
    /// held past their key, over the groups pending, the newcomer's counted), at most half the pool; for a group that
    /// showed a key, half the pool (so a keyed client's burst stands against a flood of groups; the group is an
    /// address, not a key, so a client with no key behind the same NAT or /64 may hold that half too, and no more). A newcomer of a group that
    /// showed a key may also take, at once, a pending slot of another group that has not, while its own group has fewer
    /// pending than its cap.
    fn victim(&self, inner: &SlotsInner, group: IpAddr, now: Instant) -> Option<usize> {
        let mut counts: HashMap<IpAddr, usize> = HashMap::new();
        for pending in &inner.pending {
            *counts.entry(pending.group).or_default() += 1;
        }
        let groups = counts.len() + usize::from(!counts.contains_key(&group));
        let admitted = inner.open - inner.pending.len();
        let pool = self.limits.connections.saturating_sub(admitted);
        let share = (pool / groups.max(1)).max(1);
        // half, rounded up: a keyed client holding one slot past its key keeps a burst of half the slots
        let half = pool.div_ceil(2).max(1);
        let cap = |of: &IpAddr| {
            if inner.admitted.contains_key(of) {
                half
            } else {
                share.min(half)
            }
        };
        let newcomer_pending = counts.get(&group).copied().unwrap_or(0);
        let newcomer_takes = inner.admitted.contains_key(&group) && newcomer_pending < cap(&group);
        let mut best: Option<(usize, usize)> = None;
        // oldest first: the first that may go of each group is its oldest
        for (at, pending) in inner.pending.iter().enumerate() {
            let count = counts.get(&pending.group).copied().unwrap_or(0);
            let keyed = inner.admitted.contains_key(&pending.group);
            let taken = newcomer_takes && !keyed && pending.group != group;
            let may_go = now.saturating_duration_since(pending.since) >= self.limits.pending_grace
                || count > cap(&pending.group)
                || taken;
            if may_go && best.is_none_or(|(most, _)| count > most) {
                best = Some((count, at));
            }
        }
        best.map(|(_, at)| at)
    }

    /// Evicts the pending connection at `at`: its slot passes to the new one.
    fn evict(inner: &mut SlotsInner, at: usize) {
        if let Some(pending) = inner.pending.remove(at) {
            inner.open -= 1;
            pending.evict.evicted.store(true, Ordering::SeqCst);
            pending.evict.notify.notify_one();
            tracing::debug!(group = %pending.group, "a pending connection was evicted for a newer one");
        }
    }

    /// A slot for a new connection from `peer`, pending: when every slot is held, one evicted for it
    /// ([`Slots::victim`]); `None` when none may go.
    pub(super) fn take(self: &Arc<Self>, peer: IpAddr) -> Option<Slot> {
        let group = group_of(peer);
        let now = Instant::now();
        let mut inner = lock(&self.inner);
        if inner.open >= self.limits.connections {
            let at = self.victim(&inner, group, now)?;
            Self::evict(&mut inner, at);
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let evict = Arc::new(Evict::default());
        inner.open += 1;
        inner.pending.push_back(Pending {
            id,
            group,
            since: now,
            evict: Arc::clone(&evict),
        });
        Some(Slot {
            slots: Arc::clone(self),
            id,
            group,
            evict,
            admitted: AtomicBool::new(false),
        })
    }

    #[cfg(test)]
    pub(super) fn counts(&self) -> (usize, usize) {
        let inner = lock(&self.inner);
        (inner.open, inner.pending.len())
    }
}

/// A connection's slot, given back when dropped.
pub(super) struct Slot {
    slots: Arc<Slots>,
    id: u64,
    group: IpAddr,
    evict: Arc<Evict>,
    admitted: AtomicBool,
}

impl Slot {
    /// A request on it passed its key: no longer pending.
    pub(super) fn admit(&self) {
        // each request of a keep-alive connection: once is enough
        if self.admitted() {
            return;
        }
        let mut inner = lock(&self.slots.inner);
        // an evicted one is closing: its slot is another's now
        if !self.evict.evicted.load(Ordering::SeqCst) && !self.admitted.swap(true, Ordering::SeqCst) {
            inner.pending.retain(|pending| pending.id != self.id);
            *inner.admitted.entry(self.group).or_default() += 1;
        }
    }

    fn admitted(&self) -> bool {
        self.admitted.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub(super) fn evicted(&self) -> bool {
        self.evict.evicted.load(Ordering::SeqCst)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut inner = lock(&self.slots.inner);
        // an evicted slot was passed on when it was evicted
        if self.evict.evicted.load(Ordering::SeqCst) {
            return;
        }
        inner.open -= 1;
        if self.admitted() {
            let counted = inner.admitted.get_mut(&self.group);
            debug_assert!(counted.is_some(), "an admitted slot's group {} is counted", self.group);
            if let Some(count) = counted {
                *count -= 1;
                if *count == 0 {
                    inner.admitted.remove(&self.group);
                }
            }
        } else {
            inner.pending.retain(|pending| pending.id != self.id);
        }
    }
}

/// What a connection's watch sees of it: its slot, its age, and since when a write has waited.
pub(super) struct Watch {
    start: Instant,
    /// Milliseconds from `start` to when the write waiting now began, plus one; 0 when none waits.
    stalled: AtomicU64,
    pub(super) slot: Slot,
}

impl Watch {
    fn new(slot: Slot) -> Self {
        Watch {
            start: Instant::now(),
            stalled: AtomicU64::new(0),
            slot,
        }
    }

    fn now(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn waiting(&self, waiting: bool) {
        if !waiting {
            self.stalled.store(0, Ordering::Relaxed);
        } else if self.stalled.load(Ordering::Relaxed) == 0 {
            self.stalled.store(self.now() + 1, Ordering::Relaxed);
        }
    }

    /// Why the connection is to be closed now, if it is.
    fn expired(&self, limits: &Limits) -> Option<&'static str> {
        let now = self.now();
        let millis = |duration: Duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        if !self.slot.admitted() && now > millis(limits.first_head_timeout) {
            return Some("no request passed its key in time");
        }
        let stalled = self.stalled.load(Ordering::Relaxed);
        if stalled > 0 && now.saturating_sub(stalled - 1) > millis(limits.write_stall) {
            return Some("the client took none of its answer in time");
        }
        None
    }
}

/// A connection's stream, its waiting writes noted in its [`Watch`].
struct Watched<S> {
    inner: S,
    watch: Arc<Watch>,
}

impl<S: AsyncRead + Unpin> AsyncRead for Watched<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let polled = Pin::new(&mut self.inner).poll_write(cx, buf);
        self.watch.waiting(polled.is_pending());
        polled
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let polled = Pin::new(&mut self.inner).poll_write_vectored(cx, bufs);
        self.watch.waiting(polled.is_pending());
        polled
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let polled = Pin::new(&mut self.inner).poll_flush(cx);
        self.watch.waiting(polled.is_pending());
        polled
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// A piece for an answer's body, from the call's thread.
pub(super) enum Out {
    /// The whole answer.
    Whole {
        status: u16,
        content_type: &'static str,
        body: Bytes,
    },
    /// An answer that streams, of this type: its pieces follow, then [`Out::End`].
    Start(&'static str),
    Data(Bytes),
    /// The streamed answer is whole: only after it does its body end cleanly.
    End,
    /// The streamed answer failed part way.
    Abort,
}

/// When a call let its answer go (its thread done with it), from which its client has [`Limits::write_stall`] to take
/// the rest.
#[derive(Default)]
pub(super) struct Cut {
    ended: Mutex<Option<Instant>>,
}

impl Cut {
    pub(super) fn end(&self) {
        lock(&self.ended).get_or_insert_with(Instant::now);
    }

    fn ended(&self) -> Option<Instant> {
        *lock(&self.ended)
    }
}

/// An answer's body: whole, or the pieces of a call as they come.
pub(super) enum Body {
    Full(Option<Bytes>),
    Stream {
        pieces: mpsc::Receiver<Out>,
        cut: Arc<Cut>,
        /// The time a client has to take the rest once the call let its answer go; past it the body fails and the
        /// connection is closed, however slowly the client has been reading.
        stall: Duration,
        /// The wake at the cut, once the call ended.
        wake: Option<Pin<Box<tokio::time::Sleep>>>,
        /// [`Out::End`] came: the body ends cleanly. Any other end (a call stopped, a panic, a piece not taken in time)
        /// is an error, so the chunked body is left without its last chunk and a client does not take it as whole.
        ended: bool,
    },
}

impl hyper::body::Body for Body {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        let (pieces, cut, stall, wake, ended) = match self.get_mut() {
            Body::Full(bytes) => return Poll::Ready(bytes.take().map(|bytes| Ok(Frame::data(bytes)))),
            Body::Stream {
                pieces,
                cut,
                stall,
                wake,
                ended,
            } => (pieces, cut, *stall, wake, ended),
        };
        if let Some(at) = cut.ended() {
            let deadline = at + stall;
            let wake = wake.get_or_insert_with(|| Box::pin(tokio::time::sleep_until(deadline.into())));
            if Instant::now() >= deadline || wake.as_mut().poll(cx).is_ready() {
                return Poll::Ready(Some(Err(io::Error::other(
                    "the client did not take its answer in time",
                ))));
            }
        }
        loop {
            return match pieces.poll_recv(cx) {
                Poll::Ready(Some(Out::Data(bytes))) => Poll::Ready(Some(Ok(Frame::data(bytes)))),
                Poll::Ready(Some(Out::End)) => {
                    *ended = true;
                    continue;
                }
                Poll::Ready(Some(Out::Abort)) => Poll::Ready(Some(Err(io::Error::other("the answer failed part way")))),
                // never sent after the start
                Poll::Ready(Some(Out::Whole { .. } | Out::Start(_))) => continue,
                Poll::Ready(None) if *ended => Poll::Ready(None),
                Poll::Ready(None) => Poll::Ready(Some(Err(io::Error::other("the answer ended before its end")))),
                Poll::Pending => Poll::Pending,
            };
        }
    }

    fn is_end_stream(&self) -> bool {
        matches!(self, Body::Full(None))
    }

    fn size_hint(&self) -> SizeHint {
        match self {
            Body::Full(Some(bytes)) => SizeHint::with_exact(bytes.len() as u64),
            Body::Full(None) => SizeHint::with_exact(0),
            Body::Stream { .. } => SizeHint::default(),
        }
    }
}

/// Accepts on `listener` until `shutdown`, each connection on a task of its own; the exit code.
pub(super) async fn serve(
    listener: std::net::TcpListener,
    state: Arc<State>,
    tls: Option<Arc<rustls::ServerConfig>>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> i32 {
    let listener = match listener
        .set_nonblocking(true)
        .and_then(|()| tokio::net::TcpListener::from_std(listener))
    {
        Ok(listener) => listener,
        Err(error) => {
            tracing::error!("the listener did not start: {error}");
            return 1;
        }
    };
    let acceptor = tls.map(tokio_rustls::TlsAcceptor::from);
    let refusing = Arc::new(Semaphore::new(REFUSING));
    tokio::pin!(shutdown);
    loop {
        let (stream, peer) = tokio::select! {
            () = &mut shutdown => return 0,
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(error) => {
                    // out of descriptors, or a connection reset before it was taken: the next one may come
                    tracing::warn!("a connection was not accepted: {error}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            },
        };
        let Some(slot) = state.slots.take(peer.ip()) else {
            tracing::warn!(
                "a connection past the {} open at once was refused",
                state.limits.connections
            );
            if acceptor.is_none() {
                if let Ok(permit) = Arc::clone(&refusing).try_acquire_owned() {
                    tokio::spawn(async move {
                        refuse(stream).await;
                        drop(permit);
                    });
                }
            }
            continue;
        };
        let _ = stream.set_nodelay(true);
        let state = Arc::clone(&state);
        let acceptor = acceptor.clone();
        tokio::spawn(async move {
            let watch = Arc::new(Watch::new(slot));
            let stream = Watched {
                inner: stream,
                watch: Arc::clone(&watch),
            };
            match acceptor {
                None => connection(stream, state, watch).await,
                Some(acceptor) => {
                    let evicted = Arc::clone(&watch.slot.evict);
                    tokio::select! {
                        accepted = tokio::time::timeout(state.limits.handshake_timeout, acceptor.accept(stream)) => {
                            match accepted {
                                Ok(Ok(stream)) => connection(stream, state, watch).await,
                                Ok(Err(error)) => tracing::debug!("a TLS handshake failed: {error}"),
                                Err(_) => tracing::debug!("a TLS handshake did not finish in time"),
                            }
                        }
                        () = evicted.notify.notified() => tracing::debug!("a connection in its handshake was evicted"),
                    }
                }
            }
        });
        // the new connection reads the head it may have sent before the next is accepted, so a burst passes its key
        // rather than waiting pending behind the whole backlog
        tokio::task::yield_now().await;
    }
}

/// The answer to a connection past the cap: 503, then its write side shut and what it sent read for a moment, so the
/// client reads the answer rather than a reset.
async fn refuse(mut stream: tokio::net::TcpStream) {
    let body = moqui_ml_api::error_json(
        "server_error",
        Some("too_many_connections"),
        None,
        "the helper has as many connections open as it takes; try again",
    )
    .to_string();
    let answer = format!(
        "HTTP/1.1 503 Service Unavailable\r\ncontent-type: application/json\r\ncontent-length: {}\r\nretry-after: 1\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let answered = async {
        stream.write_all(answer.as_bytes()).await?;
        stream.shutdown().await?;
        let mut sink = [0_u8; 4096];
        let mut read = 0;
        while read < 64 * 1024 {
            match stream.read(&mut sink).await? {
                0 => break,
                n => read += n,
            }
        }
        Ok::<(), io::Error>(())
    };
    let _ = tokio::time::timeout(Duration::from_secs(2), answered).await;
}

/// One connection's requests, until it ends, its [`Watch`] closes it, or it is evicted.
async fn connection<S>(stream: S, state: Arc<State>, watch: Arc<Watch>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let limits = state.limits.clone();
    let handler_watch = Arc::clone(&watch);
    let service = hyper::service::service_fn(move |request| {
        let state = Arc::clone(&state);
        let watch = Arc::clone(&handler_watch);
        async move { Ok::<_, Infallible>(super::routes::handle(state, request, watch).await) }
    });
    let mut builder = hyper::server::conn::http1::Builder::new();
    builder
        .timer(TokioTimer::new())
        .header_read_timeout(limits.header_timeout)
        .max_buf_size(MAX_HEAD)
        .keep_alive(true);
    let served = builder.serve_connection(TokioIo::new(stream), service);
    let watched = async {
        let mut every = tokio::time::interval(WATCH_EVERY);
        loop {
            every.tick().await;
            if let Some(why) = watch.expired(&limits) {
                return why;
            }
        }
    };
    let evicted = Arc::clone(&watch.slot.evict);
    tokio::select! {
        ended = served => {
            if let Err(error) = ended {
                tracing::debug!("a connection ended: {error}");
            }
        }
        why = watched => tracing::debug!("a connection was closed: {why}"),
        () = evicted.notify.notified() => tracing::debug!("a pending connection was closed for a newer one"),
    }
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
