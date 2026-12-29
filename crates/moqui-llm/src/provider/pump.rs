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

//! The reader-thread pump (plan 4.2): a short-lived thread drains a response body into a bounded channel, and the
//! step thread waits on the channel [`WAIT`] at a time, checking the cancel token, the deadline and the idle limit in
//! between, so a read blocked on a silent server never delays a cancel. The request itself is sent on the reader
//! thread ([`open`]), so the wait for the response headers is bounded the same way. The opener gets an [`Abort`] that
//! is set once the call is canceled or the step thread stops listening, and an HTTP opener passes it to the request
//! (`moqui_core::outbound::open_with_abort`), which then closes its connection, before the headers or in the body. The
//! reader thread ends at the end of the body, at a read error (an aborted read is one), or at its next read once the
//! step thread has stopped listening.

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use moqui_lib::sync::Abort;

/// How long the step thread waits for bytes before it checks the cancel token, the deadline and the idle limit.
pub const WAIT: Duration = Duration::from_millis(500);

/// The bytes of one read.
const READ_SIZE: usize = 16 * 1024;

/// Reads in the channel before the reader waits for the step thread.
const CHANNEL_SIZE: usize = 32;

/// A flag a run (or a test) sets to stop a call. Clones share it.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_canceled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// The limits of one pump.
#[derive(Clone, Debug)]
pub struct Limits {
    /// When the whole call must end.
    pub deadline: Option<Instant>,
    /// The longest time without a byte.
    pub idle: Duration,
    /// How long one wait on the channel is.
    pub wait: Duration,
    /// Told when a request under these limits goes out ([`Limits::telling`]).
    pub sent: Sent,
}

/// Whether a request went out to its server: from its start, until its connection is known not to have been made. A call
/// whose caller goes away while the connection is being made counts as sent. Clones share it.
#[derive(Clone, Debug, Default)]
pub struct Sent(Arc<AtomicBool>);

impl Sent {
    pub fn set(&self, sent: bool) {
        self.0.store(sent, Ordering::SeqCst);
    }

    pub fn get(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

impl Limits {
    pub fn new(idle: Duration, deadline: Option<Instant>) -> Self {
        Self {
            deadline,
            idle,
            wait: WAIT,
            sent: Sent::default(),
        }
    }

    /// The same limits, `sent` told when the request goes out.
    #[must_use]
    pub fn telling(self, sent: &Sent) -> Self {
        Self {
            sent: sent.clone(),
            ..self
        }
    }
}

/// How a pump ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// The body ended.
    Done,
    /// The handler asked to stop (it saw the end of the stream, or a fatal frame).
    Stopped,
    Canceled,
    /// The deadline passed.
    Deadline,
    /// No byte came within the idle limit.
    Idle,
    /// A read failed.
    Failed(String),
}

enum Chunk {
    Head {
        status: u16,
        headers: Vec<(String, String)>,
    },
    OpenFailed(String),
    Bytes(Vec<u8>),
    End,
    Failed(String),
}

/// What opens a response on the reader thread: its status, headers and body, or why it failed. It should stop (and its
/// body's reads fail) once the [`Abort`] it is given is set.
pub type Opener = Box<dyn FnOnce(Abort) -> Result<(u16, Vec<(String, String)>, Box<dyn Read + Send>), String> + Send>;

/// The body of a response opened by [`open`], read on its reader thread.
pub struct Stream {
    receiver: mpsc::Receiver<Chunk>,
    last_bytes: Instant,
    /// Set when the stream is dropped: the step thread stopped listening, so the opener's [`Abort`] is set.
    abandoned: Arc<AtomicBool>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.abandoned.store(true, Ordering::SeqCst);
    }
}

/// How [`open`] went.
pub enum Opened {
    Head {
        status: u16,
        headers: Vec<(String, String)>,
        stream: Stream,
    },
    /// The request failed before its response headers.
    Failed(String),
    /// A limit or the cancel token ended the wait for the headers.
    Ended(End),
}

/// Send the request on a reader thread (`opener`), which then drains the body, and wait for the response headers as
/// the body is waited for: [`WAIT`] at a time, checking the cancel token, the deadline and the idle limit.
///
/// The opener's [`Abort`] is set once `cancel` is, or once the step thread stops listening (a limit ended the wait,
/// or the [`Stream`] was dropped). `keep` lives on the reader thread until it ends, so a resource the call holds (an
/// endpoint's slot) is given back once the request's connection is closed, since the server then stops working on it:
/// within moments of a cancel for an opener that honors the abort, and only when the server answers for one that does
/// not.
pub fn open<K: Send + 'static>(opener: Opener, keep: K, limits: &Limits, cancel: &CancelToken) -> Opened {
    let (sender, receiver) = mpsc::sync_channel::<Chunk>(CHANNEL_SIZE);
    let abandoned = Arc::new(AtomicBool::new(false));
    let abort = {
        let cancel = cancel.clone();
        let abandoned = Arc::clone(&abandoned);
        Abort::new(move || cancel.is_canceled() || abandoned.load(Ordering::SeqCst))
    };
    let spawned = std::thread::Builder::new()
        .name("llm-stream".to_string())
        .spawn(move || {
            let _keep = keep;
            match opener(abort) {
                Ok((status, headers, reader)) => {
                    if sender.send(Chunk::Head { status, headers }).is_ok() {
                        read_into(reader, &sender);
                    }
                }
                Err(error) => {
                    let _ = sender.send(Chunk::OpenFailed(error));
                }
            }
        });
    if let Err(error) = spawned {
        return Opened::Failed(format!("the stream reader thread did not start: {error}"));
    }
    let mut stream = Stream {
        receiver,
        last_bytes: Instant::now(),
        abandoned,
    };
    match stream.next(limits, cancel) {
        Ok(Chunk::Head { status, headers }) => Opened::Head {
            status,
            headers,
            stream,
        },
        Ok(Chunk::OpenFailed(error) | Chunk::Failed(error)) => Opened::Failed(error),
        Ok(Chunk::Bytes(_) | Chunk::End) => Opened::Failed("the response had no headers".to_string()),
        Err(end) => Opened::Ended(end),
    }
}

impl Stream {
    /// The next chunk, waiting [`WAIT`] at a time with the checks in between.
    fn next(&mut self, limits: &Limits, cancel: &CancelToken) -> Result<Chunk, End> {
        loop {
            if cancel.is_canceled() {
                return Err(End::Canceled);
            }
            let now = Instant::now();
            if limits.deadline.is_some_and(|deadline| now >= deadline) {
                return Err(End::Deadline);
            }
            let quiet = now.duration_since(self.last_bytes);
            if quiet >= limits.idle {
                return Err(End::Idle);
            }
            // wait no longer than the nearest limit
            let mut wait = limits.wait.min(limits.idle.saturating_sub(quiet));
            if let Some(deadline) = limits.deadline {
                wait = wait.min(deadline.saturating_duration_since(now));
            }
            match self.receiver.recv_timeout(wait.max(Duration::from_millis(1))) {
                // the opener's abort follows the cancel, so a failure after a cancel is the cancel's
                Ok(Chunk::OpenFailed(_) | Chunk::Failed(_)) if cancel.is_canceled() => return Err(End::Canceled),
                Ok(chunk) => {
                    self.last_bytes = Instant::now();
                    return Ok(chunk);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(Chunk::End),
            }
        }
    }

    /// Drain the body, passing each read to `on_bytes` (which returns false to stop), until it ends or a limit, the
    /// cancel token or the handler stops it.
    pub fn pump(mut self, limits: &Limits, cancel: &CancelToken, mut on_bytes: impl FnMut(&[u8]) -> bool) -> End {
        loop {
            match self.next(limits, cancel) {
                Ok(Chunk::Bytes(bytes)) => {
                    if !on_bytes(&bytes) {
                        return End::Stopped;
                    }
                }
                Ok(Chunk::End) => return End::Done,
                Ok(Chunk::Failed(error) | Chunk::OpenFailed(error)) => return End::Failed(error),
                Ok(Chunk::Head { .. }) => {}
                Err(end) => return end,
            }
        }
    }
}

/// Drain `reader` on a reader thread, passing each read to `on_bytes` (which returns false to stop), until the body
/// ends or a limit, the cancel token or the handler stops it.
pub fn pump(
    reader: Box<dyn Read + Send>,
    limits: &Limits,
    cancel: &CancelToken,
    on_bytes: impl FnMut(&[u8]) -> bool,
) -> End {
    match open(Box::new(move |_| Ok((200, Vec::new(), reader))), (), limits, cancel) {
        Opened::Head { stream, .. } => stream.pump(limits, cancel, on_bytes),
        Opened::Failed(error) => End::Failed(error),
        Opened::Ended(end) => end,
    }
}

fn read_into(mut reader: Box<dyn Read + Send>, sender: &mpsc::SyncSender<Chunk>) {
    let mut buffer = vec![0u8; READ_SIZE];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => {
                let _ = sender.send(Chunk::End);
                return;
            }
            Ok(count) => {
                if sender.send(Chunk::Bytes(buffer[..count].to_vec())).is_err() {
                    return;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => {
                let _ = sender.send(Chunk::Failed(error.to_string()));
                return;
            }
        }
    }
}

#[cfg(test)]
#[path = "pump_tests.rs"]
mod tests;
