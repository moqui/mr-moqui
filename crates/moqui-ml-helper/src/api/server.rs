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
//! - **Connections** are at most [`Limits::connections`] at once; past that one is answered 503 and closed (closed
//!   with TLS, before its handshake).
//! - **Time**: the TLS handshake within [`Limits::handshake_timeout`], each request's head within
//!   [`Limits::header_timeout`] (hyper's), its body within [`Limits::body_timeout`] (the routes'). A watch on the
//!   connection's bytes ([`Watch`]) closes it when it is idle with nothing in hand past [`Limits::idle_timeout`], or
//!   when the client has taken none of an answer for [`Limits::write_stall`]: so a slow client holds a connection and a
//!   call only so long, and a call whose client is gone is stopped (its answer's channel closes).

use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use bytes::Bytes;
use hyper::body::{Frame, SizeHint};
use hyper_util::rt::{TokioIo, TokioTimer};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::sync::{mpsc, Semaphore};

use super::{Limits, State};

/// The most bytes hyper buffers of a request's head.
const MAX_HEAD: usize = 64 * 1024;
/// How often a connection's [`Watch`] is looked at.
const WATCH_EVERY: Duration = Duration::from_millis(250);

/// What a connection's watch sees of it: when bytes last moved, since when a write has waited, and the requests in
/// hand (a handler running, or an answer streaming).
pub(super) struct Watch {
    start: Instant,
    /// Milliseconds from `start` to the last read or write that moved bytes.
    last: AtomicU64,
    /// Milliseconds from `start` to when the write waiting now began, plus one; 0 when none waits.
    stalled: AtomicU64,
    busy: AtomicUsize,
}

impl Watch {
    fn new() -> Self {
        Watch {
            start: Instant::now(),
            last: AtomicU64::new(0),
            stalled: AtomicU64::new(0),
            busy: AtomicUsize::new(0),
        }
    }

    fn now(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn touch(&self) {
        self.last.store(self.now(), Ordering::Relaxed);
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
        let stalled = self.stalled.load(Ordering::Relaxed);
        if stalled > 0 && now.saturating_sub(stalled - 1) > millis(limits.write_stall) {
            return Some("the client took none of its answer in time");
        }
        let idle = now.saturating_sub(self.last.load(Ordering::Relaxed));
        if self.busy.load(Ordering::Relaxed) == 0 && idle > millis(limits.idle_timeout) {
            return Some("the connection was idle");
        }
        None
    }
}

/// A request in hand, until it is dropped (with the handler, or with the answer it streams).
pub(super) struct Busy(Arc<Watch>);

impl Busy {
    pub(super) fn new(watch: &Arc<Watch>) -> Self {
        watch.busy.fetch_add(1, Ordering::Relaxed);
        Busy(Arc::clone(watch))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.touch();
        self.0.busy.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A connection's stream, its bytes noted in its [`Watch`].
struct Watched<S> {
    inner: S,
    watch: Arc<Watch>,
}

impl<S: AsyncRead + Unpin> AsyncRead for Watched<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let polled = Pin::new(&mut self.inner).poll_read(cx, buf);
        if matches!(polled, Poll::Ready(Ok(()))) && buf.filled().len() > before {
            self.watch.touch();
        }
        polled
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let polled = Pin::new(&mut self.inner).poll_write(cx, buf);
        self.noted(&polled);
        polled
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let polled = Pin::new(&mut self.inner).poll_write_vectored(cx, bufs);
        self.noted(&polled);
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

impl<S> Watched<S> {
    fn noted(&self, polled: &Poll<io::Result<usize>>) {
        self.watch.waiting(polled.is_pending());
        if matches!(polled, Poll::Ready(Ok(written)) if *written > 0) {
            self.watch.touch();
        }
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
        /// The request stays in hand while its answer streams.
        _busy: Busy,
    },
}

impl hyper::body::Body for Body {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        match self.get_mut() {
            Body::Full(bytes) => Poll::Ready(bytes.take().map(|bytes| Ok(Frame::data(bytes)))),
            Body::Stream { pieces, .. } => loop {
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
            },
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
    let slots = Arc::new(Semaphore::new(state.limits.connections));
    tokio::pin!(shutdown);
    loop {
        let stream = tokio::select! {
            () = &mut shutdown => return 0,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(error) => {
                    // out of descriptors, or a connection reset before it was taken: the next one may come
                    tracing::warn!("a connection was not accepted: {error}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            },
        };
        let Ok(slot) = Arc::clone(&slots).try_acquire_owned() else {
            tracing::warn!(
                "a connection past the {} open at once was refused",
                state.limits.connections
            );
            if acceptor.is_none() {
                tokio::spawn(refuse(stream));
            }
            continue;
        };
        let _ = stream.set_nodelay(true);
        let state = Arc::clone(&state);
        let acceptor = acceptor.clone();
        tokio::spawn(async move {
            let _slot = slot;
            let watch = Arc::new(Watch::new());
            let stream = Watched {
                inner: stream,
                watch: Arc::clone(&watch),
            };
            match acceptor {
                None => connection(stream, state, watch).await,
                Some(acceptor) => {
                    match tokio::time::timeout(state.limits.handshake_timeout, acceptor.accept(stream)).await {
                        Ok(Ok(stream)) => connection(stream, state, watch).await,
                        Ok(Err(error)) => tracing::debug!("a TLS handshake failed: {error}"),
                        Err(_) => tracing::debug!("a TLS handshake did not finish in time"),
                    }
                }
            }
        });
    }
}

/// The answer to a connection past the cap: 503, and closed.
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
    let _ = tokio::time::timeout(Duration::from_secs(2), stream.write_all(answer.as_bytes())).await;
}

/// One connection's requests, until it ends or its [`Watch`] closes it.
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
    tokio::select! {
        ended = served => {
            if let Err(error) = ended {
                tracing::debug!("a connection ended: {error}");
            }
        }
        why = watched => tracing::debug!("a connection was closed: {why}"),
    }
}
