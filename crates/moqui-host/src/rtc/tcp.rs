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

//! ICE-TCP, passive (plans/archive/Comms-Framework.md §6.5, W4): a TCP listener on `media-server@tcp-port` for browsers that cannot
//! reach the UDP media port, tried before a TURN relay. Each connection carries ICE and DTLS-SRTP datagrams framed as
//! RFC 4571 says (a two-byte length before each). A thread per connection reads and hands each datagram to the driver, on
//! a queue of their own ([`Frame`], at most [`QUEUE`]) that the driver takes a few of a turn, so signaling and the UDP
//! media go on whatever a connection sends. The driver writes back through the connection's stream and never waits for it
//! ([`Writer`]): what does not fit in its send buffer is dropped, as a full UDP buffer would. A connection is read
//! no faster than [`RATE`] datagrams a second and with at most [`WAITING`] of its own in the queue (past either its
//! sender waits, as TCP has it), and closed once [`REFUSED`] of its datagrams in a row were no leg's. At most [`MAX_CONNECTIONS`] connections, [`PER_SOURCE`] of
//! them from one source (an IPv6 /64 is one), and one that sends nothing for [`IDLE`] is closed (a browser's ICE
//! consent checks come every few seconds) (plans/archive/High-Level-Review.md HL-032). Until a leg has taken one of its
//! datagrams, which the ICE check that proves the leg's password is the first of, a connection holds one of the
//! [`MAX_WAITING`] places of those waiting for that, [`WAITING_PER_SOURCE`] of them from one source, and is closed
//! [`PROVE_WITHIN`] after it opened.

use std::collections::HashMap;
use std::io::{ErrorKind, Read};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::source_guard::{SourceSlot, SourceSlots};
use moqui_lib::sync::lock;

/// The most ICE-TCP connections at once.
const MAX_CONNECTIONS: usize = 1_000;
/// Of [`MAX_CONNECTIONS`], those one source may hold (an office's browsers behind one address among them).
const PER_SOURCE: usize = 64;
/// Of [`MAX_CONNECTIONS`], those no leg has taken a datagram of yet, and those of them one source may hold.
const MAX_WAITING: usize = 500;
const WAITING_PER_SOURCE: usize = 16;
/// How long a connection may be open before a leg takes a datagram of it: a browser's checks start as it opens.
const PROVE_WITHIN: Duration = Duration::from_secs(15);
/// A connection that sends nothing for this long is closed.
const IDLE: Duration = Duration::from_secs(30);
/// The largest datagram in a frame.
const MAX_FRAME: usize = 2_048;
/// The datagrams of all connections that wait for the driver; past it one is dropped, as a full UDP buffer would.
const QUEUE: usize = 2_048;
/// The datagrams of one connection among them.
const WAITING: usize = 16;
/// The datagrams a second one connection is read at, and at once: several times what a browser sends in a call with its
/// camera and its screen.
const RATE: f64 = 3_000.0;
/// The datagrams in a row that no leg took, after which a connection is closed.
const REFUSED: usize = 100;

/// A connection as its reader and the driver share it.
pub(crate) struct Conn {
    pub(crate) from: SocketAddr,
    /// Its datagrams in the queue.
    waiting: AtomicUsize,
    /// Its datagrams no leg took since the last one that was.
    refused: AtomicUsize,
    /// Its place among those no leg has taken a datagram of ([`MAX_WAITING`]), until one does.
    unproven: Mutex<Option<SourceSlot>>,
    /// A leg took a datagram of it.
    proven: AtomicBool,
}

impl Conn {
    fn new(from: SocketAddr, unproven: Option<SourceSlot>) -> Self {
        Conn {
            from,
            waiting: AtomicUsize::new(0),
            refused: AtomicUsize::new(0),
            unproven: Mutex::new(unproven),
            proven: AtomicBool::new(false),
        }
    }
}

/// A datagram of a connection, on its way to the driver.
pub(crate) struct Frame {
    pub(crate) conn: Arc<Conn>,
    pub(crate) data: Vec<u8>,
}

impl Frame {
    #[cfg(test)]
    pub(crate) fn for_test(from: SocketAddr, data: Vec<u8>) -> Self {
        let conn = Conn::new(from, None);
        conn.waiting.store(1, Ordering::Relaxed);
        Frame {
            conn: Arc::new(conn),
            data,
        }
    }

    /// The driver handled it: `taken` when a leg took it.
    pub(crate) fn done(self, taken: bool) {
        if taken {
            self.conn.refused.store(0, Ordering::Relaxed);
            if !self.conn.proven.swap(true, Ordering::AcqRel) {
                lock(&self.conn.unproven).take();
            }
        } else {
            self.conn.refused.fetch_add(1, Ordering::Relaxed);
        }
        self.conn.waiting.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The most of a connection's data that waits in its send buffer: about a second of video. What the system would let it
/// grow to is many seconds, all of them late.
const SEND_BUFFER: usize = 256 * 1024;
/// A connection that takes nothing for this long is closed: its browser is gone, or tries again.
const STUCK: Duration = Duration::from_secs(5);
/// How long a connection that took nothing is passed over where a write waits for it a moment ([`write_now`]), so one
/// that is full does not hold up the driver at each datagram.
const PASSED_OVER: Duration = if cfg!(any(target_os = "linux", target_os = "android")) {
    Duration::ZERO
} else {
    Duration::from_millis(50)
};

/// The writing half of a connection.
pub(crate) struct Writer {
    stream: TcpStream,
    /// The end of a frame of which the send buffer took the start: it goes before any other, or the browser would read
    /// the next frame's bytes as this one's.
    rest: Vec<u8>,
    /// Since when it takes nothing, and when it was last tried.
    full: Option<(Instant, Instant)>,
}

impl Writer {
    fn new(stream: TcpStream) -> Self {
        let _ = socket2::SockRef::from(&stream).set_send_buffer_size(SEND_BUFFER);
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let _ = stream.set_write_timeout(Some(Duration::from_millis(1)));
        Writer {
            stream,
            rest: Vec::new(),
            full: None,
        }
    }

    /// Writes `data` framed at `now`, as far as the send buffer takes it; false when it has no room and the datagram is
    /// dropped, an error once it took nothing for [`STUCK`].
    fn send(&mut self, len: u16, data: &[u8], now: Instant) -> std::io::Result<bool> {
        if self.full.is_some_and(|(_, tried)| now < tried + PASSED_OVER) {
            return Ok(false);
        }
        if !self.rest.is_empty() {
            let written = write_now(&self.stream, &self.rest)?;
            self.took(written, now)?;
            self.rest.drain(..written);
            if !self.rest.is_empty() {
                return Ok(false);
            }
        }
        let mut frame = Vec::with_capacity(data.len() + 2);
        frame.extend_from_slice(&len.to_be_bytes());
        frame.extend_from_slice(data);
        let written = write_now(&self.stream, &frame)?;
        self.took(written, now)?;
        if written > 0 {
            frame.drain(..written);
            self.rest = frame;
        }
        Ok(written > 0)
    }

    /// The connection took `written` bytes at `now`; an error when it took none for [`STUCK`].
    fn took(&mut self, written: usize, now: Instant) -> std::io::Result<()> {
        if written > 0 {
            self.full = None;
            return Ok(());
        }
        let since = self.full.map_or(now, |(since, _)| since);
        self.full = Some((since, now));
        if now.duration_since(since) >= STUCK {
            return Err(ErrorKind::TimedOut.into());
        }
        Ok(())
    }
}

/// How much of `data` the stream's send buffer took at once. The flag is the call's own, as the connection's reader waits
/// on the same socket.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn write_now(stream: &TcpStream, data: &[u8]) -> std::io::Result<usize> {
    match socket2::SockRef::from(stream).send_with_flags(data, libc::MSG_DONTWAIT) {
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => Ok(0),
        written => written,
    }
}

/// As on Linux, but for the stream's write timeout, a millisecond: elsewhere no flag of one call keeps a write from
/// waiting (macOS takes `MSG_DONTWAIT` for reads alone).
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn write_now(mut stream: &TcpStream, data: &[u8]) -> std::io::Result<usize> {
    match std::io::Write::write(&mut stream, data) {
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
            ) =>
        {
            Ok(0)
        }
        written => written,
    }
}

/// The writing half of each connection, by the browser's address.
pub(crate) type Streams = Arc<Mutex<HashMap<SocketAddr, Writer>>>;

/// Writes one datagram to the browser at `to`, framed, without waiting for it; a connection that fails or is stuck is closed.
pub(crate) fn send(streams: &Streams, to: SocketAddr, data: &[u8]) {
    let Ok(len) = u16::try_from(data.len()) else { return };
    let mut all = lock(streams);
    let Some(writer) = all.get_mut(&to) else { return };
    if writer.send(len, data, Instant::now()).is_err() {
        // its reader too: a browser that hears nothing more tries again
        let _ = writer.stream.shutdown(Shutdown::Both);
        all.remove(&to);
    }
}

/// Starts the listener's accept thread. The connections' datagrams come on the receiver, the driver's.
pub(crate) fn start(
    listener: TcpListener,
    streams: Streams,
    stop: Arc<AtomicBool>,
) -> std::io::Result<(std::thread::JoinHandle<()>, Receiver<Frame>)> {
    start_within(listener, streams, stop, PROVE_WITHIN)
}

fn start_within(
    listener: TcpListener,
    streams: Streams,
    stop: Arc<AtomicBool>,
    prove_within: Duration,
) -> std::io::Result<(std::thread::JoinHandle<()>, Receiver<Frame>)> {
    listener.set_nonblocking(true)?;
    let (frames, received) = sync_channel(QUEUE);
    let slots = SourceSlots::new(MAX_CONNECTIONS, PER_SOURCE);
    let waiting = SourceSlots::new(MAX_WAITING, WAITING_PER_SOURCE);
    let accept = std::thread::Builder::new()
        .name("moqui-rtc-tcp".to_string())
        .spawn(move || {
            while !stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, peer)) => {
                        let (Ok(slot), Ok(unproven)) = (slots.take(peer.ip()), waiting.take(peer.ip())) else {
                            tracing::debug!("ICE-TCP connection from {peer} refused: too many from there or in all");
                            continue;
                        };
                        let _ = stream.set_nodelay(true);
                        let _ = stream.set_nonblocking(false);
                        let Ok(writer) = stream.try_clone() else { continue };
                        lock(&streams).insert(peer, Writer::new(writer));
                        let (conn_streams, conn_frames, conn_stop) =
                            (Arc::clone(&streams), frames.clone(), Arc::clone(&stop));
                        let spawned = std::thread::Builder::new()
                            .name("moqui-rtc-tcp-conn".to_string())
                            .spawn(move || {
                                let conn = Arc::new(Conn::new(peer, Some(unproven)));
                                read_frames(stream, &conn, &conn_frames, &conn_stop, prove_within);
                                // a datagram of it may still wait for the driver: its place does not
                                lock(&conn.unproven).take();
                                lock(&conn_streams).remove(&peer);
                                drop(slot);
                            });
                        if spawned.is_err() {
                            lock(&streams).remove(&peer);
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(20)),
                    Err(e) => {
                        tracing::debug!("ICE-TCP accept failed: {e}");
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
            }
        })?;
    Ok((accept, received))
}

/// How fast one connection is read: [`RATE`] a second, as many at once.
struct Pace {
    tokens: f64,
    last: Instant,
}

impl Pace {
    fn new(now: Instant) -> Self {
        Pace {
            tokens: RATE,
            last: now,
        }
    }

    /// Count a datagram at `now`: how long to wait after it.
    fn count(&mut self, now: Instant) -> Duration {
        let passed = now.saturating_duration_since(self.last).as_secs_f64();
        self.tokens = (self.tokens + passed * RATE).min(RATE) - 1.0;
        self.last = now;
        Duration::from_secs_f64((-self.tokens / RATE).max(0.0))
    }
}

fn read_frames(
    mut stream: TcpStream,
    conn: &Arc<Conn>,
    frames: &SyncSender<Frame>,
    stop: &AtomicBool,
    prove_within: Duration,
) {
    let peer = conn.from;
    let opened = Instant::now();
    let mut pace = Pace::new(Instant::now());
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let mut buf: Vec<u8> = Vec::with_capacity(4_096);
    let mut chunk = [0u8; 4_096];
    let mut heard = Instant::now();
    while !stop.load(Ordering::Acquire) {
        if !conn.proven.load(Ordering::Acquire) && opened.elapsed() >= prove_within {
            tracing::debug!("ICE-TCP connection from {peer} closed: no call took what it sent within {prove_within:?}");
            return;
        }
        match stream.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => {
                heard = Instant::now();
                buf.extend_from_slice(&chunk[..n]);
            }
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                if heard.elapsed() >= IDLE {
                    tracing::debug!("ICE-TCP connection from {peer} closed: nothing for {IDLE:?}");
                    return;
                }
                continue;
            }
            Err(_) => return,
        }
        while buf.len() >= 2 {
            let len = usize::from(u16::from_be_bytes([buf[0], buf[1]]));
            if len > MAX_FRAME {
                return;
            }
            if buf.len() < 2 + len {
                break;
            }
            let data: Vec<u8> = buf[2..2 + len].to_vec();
            buf.drain(..2 + len);
            std::thread::sleep(pace.count(Instant::now()));
            // an empty one carries nothing
            if data.is_empty() {
                continue;
            }
            while conn.waiting.load(Ordering::Acquire) >= WAITING {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            if conn.refused.load(Ordering::Relaxed) >= REFUSED {
                tracing::debug!("ICE-TCP connection from {peer} closed: no call takes what it sends");
                return;
            }
            conn.waiting.fetch_add(1, Ordering::AcqRel);
            let conn = Arc::clone(conn);
            if let Err(TrySendError::Full(frame) | TrySendError::Disconnected(frame)) =
                frames.try_send(Frame { conn, data })
            {
                frame.conn.waiting.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::{start, start_within, Pace, Streams, Writer, RATE};

    /// A browser that reads slowly: the driver never waits for it, and every frame it reads is whole and one that was
    /// sent, in order. One that reads nothing more is given up.
    #[test]
    fn a_connection_that_is_full_drops_whole_datagrams_and_goes_on() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut browser = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        let mut writer = Writer::new(server);
        let datagram = |n: u32| {
            let mut data = vec![7u8; 1_200];
            data[..4].copy_from_slice(&n.to_be_bytes());
            data
        };
        // sent until one is dropped, each a hundredth of a second after the one before
        let start = Instant::now();
        let at = |n: u32| start + Duration::from_millis(10) * n;
        let mut sent = 0u32;
        while writer.send(1_200, &datagram(sent), at(sent)).unwrap() {
            sent += 1;
            assert!(sent < 1_000_000, "the send buffer never filled");
        }
        let dropped = sent;
        browser.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut last = None;
        let mut frame = [0u8; 1_202];
        // the browser reads again, and later ones come
        while last.is_none_or(|last| last < dropped) {
            browser.read_exact(&mut frame).unwrap();
            assert_eq!(frame[..2], 1_200u16.to_be_bytes());
            let n = u32::from_be_bytes([frame[2], frame[3], frame[4], frame[5]]);
            assert_ne!(n, dropped);
            assert!(frame[6..].iter().all(|byte| *byte == 7));
            assert!(last.is_none_or(|last| last < n), "{last:?} then {n}");
            last = Some(n);
            sent += 1;
            writer.send(1_200, &datagram(sent), at(sent)).unwrap();
        }
        // full again, and nothing read
        sent += 100;
        while writer.send(1_200, &datagram(sent), at(sent)).unwrap() {
            sent += 1;
        }
        assert!(!writer
            .send(1_200, &datagram(sent), at(sent) + super::STUCK / 2)
            .unwrap());
        assert!(writer.send(1_200, &datagram(sent), at(sent) + super::STUCK).is_err());
    }

    /// A connection whose datagram a leg took stays open past the time it had for that.
    #[test]
    fn a_connection_a_leg_took_stays_open() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let within = Duration::from_millis(300);
        let (accept, frames) = start_within(listener, Streams::default(), Arc::clone(&stop), within).unwrap();
        let mut browser = TcpStream::connect(addr).unwrap();
        browser.write_all(&[0, 2, 22, 1]).unwrap();
        frames.recv_timeout(Duration::from_secs(5)).unwrap().done(true);
        std::thread::sleep(within * 2);
        browser.write_all(&[0, 2, 22, 2]).unwrap();
        let frame = frames.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(frame.data, [22, 2]);
        frame.done(true);
        stop.store(true, Ordering::Release);
        accept.join().unwrap();
    }

    /// One whose datagrams no leg takes is closed once that time is over, so it holds no place (ASVS 15.4.4).
    #[test]
    fn a_connection_no_leg_takes_is_closed() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let within = Duration::from_millis(300);
        let (accept, frames) = start_within(listener, Streams::default(), Arc::clone(&stop), within).unwrap();
        let mut stranger = TcpStream::connect(addr).unwrap();
        stranger.write_all(&[0, 2, 22, 1]).unwrap();
        frames.recv_timeout(Duration::from_secs(5)).unwrap().done(false);
        stranger.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        assert_eq!(stranger.read(&mut [0]).unwrap(), 0, "closed by the server");
        stop.store(true, Ordering::Release);
        accept.join().unwrap();
    }

    #[test]
    fn a_connection_is_read_at_its_rate_after_a_burst() {
        let now = Instant::now();
        let mut pace = Pace::new(now);
        let waits: Vec<Duration> = (0..=RATE as usize).map(|_| pace.count(now)).collect();
        assert!(waits[..waits.len() - 1].iter().all(Duration::is_zero));
        assert!(!waits[waits.len() - 1].is_zero());
        assert!(pace.count(now + Duration::from_secs(1)).is_zero());
    }

    #[test]
    fn a_connections_datagrams_come_in_order_as_the_driver_takes_them() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let (accept, frames) = start(listener, Streams::default(), Arc::clone(&stop)).unwrap();
        let mut browser = TcpStream::connect(addr).unwrap();
        // more than one connection has waiting at once
        for n in 0..40u8 {
            browser.write_all(&[0, 2, 22, n]).unwrap();
        }
        for n in 0..40u8 {
            let frame = frames.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(frame.data, [22, n]);
            assert_eq!(frame.conn.from, browser.local_addr().unwrap());
            frame.done(true);
        }
        stop.store(true, Ordering::Release);
        accept.join().unwrap();
    }
}
