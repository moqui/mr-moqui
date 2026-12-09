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

//! The agent bridge's link to its speech worker (plans/archive/Machine-Learning.md §2.7, "The transport is abstracted
//! first"; docs/interfaces/Call-Agent.md): the worker's messages, text (JSON) and binary (a leg byte and PCM16 LE),
//! behind [`Transport`], in two forms:
//!
//! - [`WsTransport`], a WebSocket to an external worker (`calls/agent@url` `ws://...`), non-blocking once connected:
//!   a write that meets a full socket waits in tungstenite's buffer for the next [`Transport::flush`];
//! - [`ChannelTransport`], one end of a pair of in-process channels ([`pair`]): the built-in worker's (`local:`,
//!   [`super::worker`]), which runs in this process with the same messages.
//!
//! The bridge's loop ([`super::agent`]) is the same over either.

use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::Duration;

use tungstenite::{Message, WebSocket};

/// How long connecting to a worker, and its handshake, may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// A message between the bridge and its worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Msg {
    /// A JSON message.
    Text(String),
    /// Audio: one leg byte, then PCM16 LE.
    Binary(Vec<u8>),
}

/// What [`Transport::try_recv`] found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Received {
    Msg(Msg),
    /// Nothing waiting now.
    Empty,
    /// The other end is gone.
    Closed,
}

/// The other end is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Closed;

/// The bridge's side of the link to a worker.
pub(crate) trait Transport: Send {
    /// Sends a message; one that cannot go at once waits for [`Transport::flush`]. Err once the other end is gone.
    fn send(&mut self, msg: Msg) -> Result<(), Closed>;
    /// The next message waiting, without waiting.
    fn try_recv(&mut self) -> Received;
    /// Sends what waits to be sent, as far as it goes without waiting.
    fn flush(&mut self) -> Result<(), Closed>;
    /// Ends the link: the other end sees it closed once it has read what was sent before.
    fn close(&mut self);
}

/// A WebSocket to an external worker.
pub(crate) struct WsTransport {
    socket: WebSocket<TcpStream>,
}

impl WsTransport {
    /// Connects to `url` (`ws://` only, checked by the caller) with an `Authorization` header when given; the socket is
    /// non-blocking after the handshake. Err `badUrl`, `unreachable` or `refused`.
    pub(crate) fn connect(url: &str, authorization: Option<String>) -> Result<WsTransport, &'static str> {
        let uri: tungstenite::http::Uri = url.parse().map_err(|_| "badUrl")?;
        let host = uri.host().ok_or("badUrl")?;
        let port = uri.port_u16().unwrap_or(80);
        let address = (host, port)
            .to_socket_addrs()
            .map_err(|_| "unreachable")?
            .next()
            .ok_or("unreachable")?;
        let tcp = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT).map_err(|_| "unreachable")?;
        tcp.set_read_timeout(Some(CONNECT_TIMEOUT)).map_err(|_| "unreachable")?;
        tcp.set_nodelay(true).map_err(|_| "unreachable")?;
        let mut request = tungstenite::ClientRequestBuilder::new(uri);
        if let Some(value) = authorization {
            request = request.with_header("Authorization", value);
        }
        let (socket, _) = tungstenite::client(request, tcp).map_err(|_| "refused")?;
        WsTransport::over(socket)
    }

    /// A socket already open (a worker's side in the tests), made non-blocking.
    pub(crate) fn over(socket: WebSocket<TcpStream>) -> Result<WsTransport, &'static str> {
        socket.get_ref().set_nonblocking(true).map_err(|_| "unreachable")?;
        Ok(WsTransport { socket })
    }
}

/// Whether a socket error only says it would wait.
fn would_block(error: &tungstenite::Error) -> bool {
    matches!(error, tungstenite::Error::Io(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut))
}

impl Transport for WsTransport {
    fn send(&mut self, msg: Msg) -> Result<(), Closed> {
        let message = match msg {
            Msg::Text(text) => Message::Text(text.into()),
            Msg::Binary(bytes) => Message::Binary(bytes.into()),
        };
        match self.socket.write(message) {
            Ok(()) => Ok(()),
            Err(error) if would_block(&error) => Ok(()),
            Err(_) => Err(Closed),
        }
    }

    fn try_recv(&mut self) -> Received {
        loop {
            return match self.socket.read() {
                Ok(Message::Binary(bytes)) => Received::Msg(Msg::Binary(bytes.to_vec())),
                Ok(Message::Text(text)) => Received::Msg(Msg::Text(text.as_str().to_string())),
                Ok(Message::Close(_)) => Received::Closed,
                // pings (answered by tungstenite at the next write or flush), pongs and raw frames
                Ok(_) => continue,
                Err(error) if would_block(&error) => Received::Empty,
                Err(_) => Received::Closed,
            };
        }
    }

    fn flush(&mut self) -> Result<(), Closed> {
        match self.socket.flush() {
            Ok(()) => Ok(()),
            Err(error) if would_block(&error) => Ok(()),
            Err(_) => Err(Closed),
        }
    }

    fn close(&mut self) {
        let _ = self.socket.close(None);
        let _ = self.socket.flush();
    }
}

/// One end of a pair of in-process channels ([`pair`]).
pub(crate) struct ChannelTransport {
    tx: Option<Sender<Msg>>,
    rx: Receiver<Msg>,
}

/// Two ends that talk to each other: what one sends, the other receives, in order.
pub(crate) fn pair() -> (ChannelTransport, ChannelTransport) {
    let (to_b, from_a) = mpsc::channel();
    let (to_a, from_b) = mpsc::channel();
    (
        ChannelTransport {
            tx: Some(to_b),
            rx: from_b,
        },
        ChannelTransport {
            tx: Some(to_a),
            rx: from_a,
        },
    )
}

impl ChannelTransport {
    /// The next message, waiting up to `wait`: `Empty` when none came.
    pub(crate) fn recv_timeout(&mut self, wait: Duration) -> Received {
        match self.rx.recv_timeout(wait) {
            Ok(msg) => Received::Msg(msg),
            Err(RecvTimeoutError::Timeout) => Received::Empty,
            Err(RecvTimeoutError::Disconnected) => Received::Closed,
        }
    }

    /// The sending half, for threads that send beside the one that receives (`None` once closed).
    pub(crate) fn sender(&self) -> Option<Sender<Msg>> {
        self.tx.clone()
    }
}

impl Transport for ChannelTransport {
    fn send(&mut self, msg: Msg) -> Result<(), Closed> {
        let tx = self.tx.as_ref().ok_or(Closed)?;
        tx.send(msg).map_err(|_| Closed)
    }

    fn try_recv(&mut self) -> Received {
        match self.rx.try_recv() {
            Ok(msg) => Received::Msg(msg),
            Err(TryRecvError::Empty) => Received::Empty,
            Err(TryRecvError::Disconnected) => Received::Closed,
        }
    }

    fn flush(&mut self) -> Result<(), Closed> {
        if self.tx.is_some() {
            Ok(())
        } else {
            Err(Closed)
        }
    }

    fn close(&mut self) {
        self.tx = None;
    }
}

#[cfg(test)]
#[path = "transport_tests.rs"]
mod tests;
