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

//! The serve mode's listener and connections (plans/Candle-Vulkan.md §6, RH2): HTTP/1.1 on hyper, over TLS when it has
//! a certificate, on a Tokio runtime of one thread (the engine's calls run on threads of their own).
//!
//! - **Connections** ([`Slots`]) are at most [`Limits::connections`] at once. A connection is *pending* until a request
//!   on it passes the key (or, with no keys, the loopback checks): at most [`Limits::pending`] are pending, and
//!   [`Limits::pending_per_peer`] of one address. A new connection past either evicts the oldest pending one (of its
//!   own address first), and one past the whole cap evicts the oldest pending one, or is answered 503 (closed, with
//!   TLS) when none is pending. So clients with no key cannot hold the connections from a client with one: a keyed
//!   client's connection passes its key within moments of opening, while an idler is the oldest pending one.
//! - **Time**: a pending connection's first request head within [`Limits::first_head_timeout`] (the TLS handshake
//!   included); each later head within [`Limits::header_timeout`] (hyper's, which also closes a keep-alive connection
//!   that long idle); a body within [`Limits::body_timeout`] (the routes'). A client that has taken none of an answer
//!   for [`Limits::write_stall`] is gone, and a streamed answer ends by its deadline ([`Body::Stream`]) however slowly
//!   its client reads: either closes the connection, which stops its call.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::IpAddr;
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

/// A pending connection, in the order they came.
struct Pending {
    id: u64,
    peer: IpAddr,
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

    /// Evicts the pending connection at `at`: its slot passes to the new one.
    fn evict(inner: &mut SlotsInner, at: usize) {
        if let Some(pending) = inner.pending.remove(at) {
            inner.open -= 1;
            pending.evict.evicted.store(true, Ordering::SeqCst);
            pending.evict.notify.notify_one();
            tracing::debug!(peer = %pending.peer, "a pending connection was evicted for a newer one");
        }
    }

    /// A slot for a new connection from `peer`, pending; `None` when every slot is held by a connection past its key.
    pub(super) fn take(self: &Arc<Self>, peer: IpAddr) -> Option<Slot> {
        let mut inner = lock(&self.inner);
        let of_peer = inner.pending.iter().filter(|pending| pending.peer == peer).count();
        if of_peer >= self.limits.pending_per_peer {
            if let Some(at) = inner.pending.iter().position(|pending| pending.peer == peer) {
                Self::evict(&mut inner, at);
            }
        }
        if inner.pending.len() >= self.limits.pending {
            Self::evict(&mut inner, 0);
        }
        if inner.open >= self.limits.connections {
            if inner.pending.is_empty() {
                return None;
            }
            Self::evict(&mut inner, 0);
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let evict = Arc::new(Evict::default());
        inner.open += 1;
        inner.pending.push_back(Pending {
            id,
            peer,
            evict: Arc::clone(&evict),
        });
        Some(Slot {
            slots: Arc::clone(self),
            id,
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
    evict: Arc<Evict>,
    admitted: AtomicBool,
}

impl Slot {
    /// A request on it passed its key: no longer pending.
    pub(super) fn admit(&self) {
        if !self.admitted.swap(true, Ordering::SeqCst) {
            let mut inner = lock(&self.slots.inner);
            inner.pending.retain(|pending| pending.id != self.id);
        }
    }

    fn admitted(&self) -> bool {
        self.admitted.load(Ordering::SeqCst)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut inner = lock(&self.slots.inner);
        // an evicted slot was passed on when it was evicted
        if !self.evict.evicted.load(Ordering::SeqCst) {
            inner.open -= 1;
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
    /// An answer that streams, of this type: its pieces follow, and it ends when the call lets its sender go.
    Start(&'static str),
    Data(Bytes),
    /// The streamed answer failed part way: its body is left unended (a chunked body without its last chunk), so a
    /// client does not take it as whole.
    Abort,
}

/// An answer's body: whole, or the pieces of a call as they come.
pub(super) enum Body {
    Full(Option<Bytes>),
    Stream {
        pieces: mpsc::Receiver<Out>,
        /// When the answer must have been taken: past it the body fails and the connection is closed, however slowly
        /// its client has been reading.
        deadline: Pin<Box<tokio::time::Sleep>>,
    },
}

impl hyper::body::Body for Body {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        match self.get_mut() {
            Body::Full(bytes) => Poll::Ready(bytes.take().map(|bytes| Ok(Frame::data(bytes)))),
            Body::Stream { pieces, deadline } => {
                if deadline.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(Some(Err(io::Error::other("the answer passed its deadline"))));
                }
                loop {
                    return match pieces.poll_recv(cx) {
                        Poll::Ready(Some(Out::Data(bytes))) => Poll::Ready(Some(Ok(Frame::data(bytes)))),
                        Poll::Ready(Some(Out::Abort)) => {
                            Poll::Ready(Some(Err(io::Error::other("the answer failed part way"))))
                        }
                        // never sent after the start
                        Poll::Ready(Some(Out::Whole { .. } | Out::Start(_))) => continue,
                        Poll::Ready(None) => Poll::Ready(None),
                        Poll::Pending => Poll::Pending,
                    };
                }
            }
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
        let Some(slot) = state.slots.take(peer.ip().to_canonical()) else {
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
