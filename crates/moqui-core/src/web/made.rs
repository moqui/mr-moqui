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

//! A response's body that a thread makes while the host sends it: spoken audio (`stream#Speech`), the steps of an image
//! and then the image (`stream#Image`). The maker sends chunks over a bounded channel ([`send_chunk`]), the host reads them
//! in order through [`MadeSource`], and either end that goes away stops the other: the client's leaving drops the source,
//! which the maker's next chunk finds.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::error::Error;
use moqui_lib::sync::lock;

use super::ResponseStream;

/// Bytes of the body, or why the rest did not come.
pub type Chunk<E> = Result<Vec<u8>, E>;

/// The body as it is made. A failure after the first chunk ends it abnormally (once what came before it is sent); the end
/// of the channel is its end.
pub struct MadeSource<E> {
    /// What it is, for an error.
    what: &'static str,
    /// The longest it waits for the next chunk.
    wait: Duration,
    /// What is sent each time this long goes by with no chunk, so that nothing on the way takes the connection for a dead
    /// one.
    idle: Option<(Duration, &'static [u8])>,
    /// Called when the body is let go, sent whole or not.
    ended: Option<Box<dyn Fn() + Send + Sync>>,
    state: Mutex<State<E>>,
}

struct State<E> {
    receiver: Receiver<Chunk<E>>,
    /// Bytes come and not yet read.
    held: Vec<u8>,
    position: u64,
    /// A failure that came after bytes still held: the next read once those are sent.
    failed: Option<E>,
    /// When the last chunk came.
    last: Instant,
}

impl<E> MadeSource<E> {
    pub fn new(what: &'static str, receiver: Receiver<Chunk<E>>, first: Vec<u8>, wait: Duration) -> Self {
        MadeSource {
            what,
            wait,
            idle: None,
            ended: None,
            state: Mutex::new(State {
                receiver,
                held: first,
                position: 0,
                failed: None,
                last: Instant::now(),
            }),
        }
    }

    /// Send `bytes` each time `every` goes by with no chunk.
    #[must_use]
    pub fn idling(mut self, every: Duration, bytes: &'static [u8]) -> Self {
        self.idle = Some((every, bytes));
        self
    }

    /// Call `ended` when the body is let go: its client went away, or has it whole. A maker that has nothing to send
    /// yet hears of a client that went away by this alone.
    #[must_use]
    pub fn on_end(mut self, ended: impl Fn() + Send + Sync + 'static) -> Self {
        self.ended = Some(Box::new(ended));
        self
    }
}

impl<E> Drop for MadeSource<E> {
    fn drop(&mut self) {
        if let Some(ended) = &self.ended {
            ended();
        }
    }
}

impl<E: std::fmt::Display + Send> crate::resource::source::ByteSource for MadeSource<E> {
    fn len(&self) -> u64 {
        ResponseStream::UNKNOWN_LENGTH
    }

    fn read_at(&self, offset: u64, max: usize) -> Result<Vec<u8>, Error> {
        let mut guard = moqui_lib::sync::lock(&self.state);
        let state = &mut *guard;
        if offset != state.position {
            return Err(Error::new(format!(
                "{} is read in order: asked for {offset}, at {}",
                self.what, state.position
            )));
        }
        if state.held.is_empty() {
            if let Some(error) = state.failed.take() {
                return Err(Error::new(error.to_string()));
            }
            let left = self.wait.saturating_sub(state.last.elapsed());
            let idle = self.idle.filter(|(every, _)| *every < left);
            match state.receiver.recv_timeout(idle.map_or(left, |(every, _)| every)) {
                Ok(Ok(bytes)) => {
                    state.held = bytes;
                    state.last = Instant::now();
                }
                Ok(Err(error)) => return Err(Error::new(error.to_string())),
                Err(RecvTimeoutError::Disconnected) => return Ok(Vec::new()),
                Err(RecvTimeoutError::Timeout) => match idle {
                    Some((_, bytes)) => state.held = bytes.to_vec(),
                    None => return Err(Error::new(format!("{} stopped coming", self.what))),
                },
            }
        }
        // what else is ready now goes in the same window, without waiting for more
        while state.held.len() < max && state.failed.is_none() {
            match state.receiver.try_recv() {
                Ok(Ok(bytes)) => {
                    state.held.extend_from_slice(&bytes);
                    state.last = Instant::now();
                }
                Ok(Err(error)) => state.failed = Some(error),
                Err(_) => break,
            }
        }
        let count = state.held.len().min(max.max(1));
        let out: Vec<u8> = state.held.drain(..count).collect();
        state.position += out.len() as u64;
        Ok(out)
    }
}

/// Send `chunk` to the body's reader, waiting while its channel is full; false when the reader is gone (the client went
/// away) or took nothing for `stall` (a client that stopped reading), which is when its maker stops.
pub fn send_chunk<E>(sender: &SyncSender<Chunk<E>>, chunk: Chunk<E>, stall: Duration) -> bool {
    let started = Instant::now();
    let mut chunk = chunk;
    loop {
        match sender.try_send(chunk) {
            Ok(()) => return true,
            Err(TrySendError::Disconnected(_)) => return false,
            Err(TrySendError::Full(back)) => {
                if started.elapsed() >= stall {
                    tracing::warn!("a stream's client took nothing for {stall:?}: its making is stopped");
                    return false;
                }
                chunk = back;
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// The bodies of a kind being made now in this process: at most `most` in all, and `each` for one user, so that one
/// user's leave room for the others'.
pub struct Places {
    most: usize,
    each: usize,
    taken: Mutex<BTreeMap<String, usize>>,
}

/// Why there is no place for another body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Full {
    /// The server makes as many as it takes.
    Server,
    /// The user has as many as one may.
    User,
}

impl Places {
    pub const fn new(most: usize, each: usize) -> Self {
        Self {
            most,
            each,
            taken: Mutex::new(BTreeMap::new()),
        }
    }

    /// A place for `user` (empty for nobody signed in, who all count as one).
    ///
    /// # Errors
    ///
    /// Which bound it is over.
    pub fn take(&'static self, user: &str) -> Result<Place, Full> {
        let mut taken = lock(&self.taken);
        if taken.get(user).is_some_and(|count| *count >= self.each) {
            return Err(Full::User);
        }
        if taken.values().sum::<usize>() >= self.most {
            return Err(Full::Server);
        }
        *taken.entry(user.to_string()).or_default() += 1;
        Ok(Place {
            places: self,
            user: user.to_string(),
        })
    }
}

/// A place among [`Places`], given back when dropped.
pub struct Place {
    places: &'static Places,
    user: String,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut taken = lock(&self.places.taken);
        if let Some(count) = taken.get_mut(&self.user) {
            *count -= 1;
            if *count == 0 {
                taken.remove(&self.user);
            }
        }
    }
}

/// Answer the request on this thread with `source`, kept by no cache.
pub fn send<E: std::fmt::Display + Send + 'static>(media_type: &str, source: MadeSource<E>) {
    super::send_stream(
        200,
        vec![
            ("Content-Type".to_string(), media_type.to_string()),
            ("Cache-Control".to_string(), "no-store".to_string()),
            ("X-Content-Type-Options".to_string(), "nosniff".to_string()),
        ],
        ResponseStream {
            source: Arc::new(source),
            offset: 0,
            length: ResponseStream::UNKNOWN_LENGTH,
        },
    );
}

#[cfg(test)]
#[path = "made_tests.rs"]
mod tests;
