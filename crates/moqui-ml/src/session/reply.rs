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

//! A call's way back to its caller (plans/archive/ML-Helper.md H-6): its events on a channel, with at most
//! [`CHUNKS_QUEUED`] chunks (speech frames, tokens) waiting for the caller at once. A script's `onFrame` or `onToken`
//! past that waits for the caller to take one, so a slow caller (the helper's writer behind a server reading slowly)
//! slows the script rather than letting its frames pile up in memory; none is dropped. The wait asks the session's
//! control every few milliseconds, so a stop, a close or the call's deadline still ends it, and a caller that let the
//! call go ends it too. The answer itself (`Event::Done`) never waits.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::{Chunk, Event};

/// The chunks of one call that may wait for its caller: about 5 s of speech frames (80 ms each), a few seconds of a
/// chat's tokens.
pub(super) const CHUNKS_QUEUED: usize = 64;

/// How often a script waiting for room asks whether it should stop.
const WAIT_POLL: Duration = Duration::from_millis(10);

/// The chunks waiting, shared by the call's [`Reply`] and its caller's [`Events`].
#[derive(Default)]
struct Budget {
    queued: Mutex<usize>,
    /// The caller let the call go: nothing it sends is read.
    gone: AtomicBool,
    changed: Condvar,
    /// The most chunks that waited at once.
    #[cfg(test)]
    peak: std::sync::atomic::AtomicUsize,
}

impl Budget {
    fn lock(&self) -> MutexGuard<'_, usize> {
        self.queued.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A call's events, for its session thread to send. Cloning shares the budget.
#[derive(Clone)]
pub(super) struct Reply {
    tx: Sender<Event>,
    budget: Arc<Budget>,
    bound: usize,
}

/// How a chunk went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sent {
    Queued,
    /// Sent once `stop` ended the wait for room (a stop, a close, the deadline).
    Stopping,
    /// The caller let the call go.
    Gone,
}

/// The events of one call, for its caller.
pub(super) struct Events {
    rx: Receiver<Event>,
    budget: Arc<Budget>,
}

/// A call's channel with at most `bound` chunks waiting.
pub(super) fn channel(bound: usize) -> (Reply, Events) {
    let (tx, rx) = mpsc::channel();
    let budget = Arc::new(Budget::default());
    (
        Reply {
            tx,
            budget: Arc::clone(&budget),
            bound: bound.max(1),
        },
        Events { rx, budget },
    )
}

impl Reply {
    /// Sends the call's answer (or an error), which never waits.
    pub(super) fn done(&self, event: Event) {
        let _ = self.tx.send(event);
    }

    /// Sends a chunk, first waiting while `bound` chunks wait for the caller. `stop` is asked every few milliseconds
    /// while it waits: true ends the wait, and the chunk is sent all the same (never dropped) and answered
    /// [`Sent::Stopping`]. `waits` is called with true as a wait begins and with false as it ends.
    pub(super) fn chunk(&self, chunk: Chunk, stop: impl Fn() -> bool, waits: impl Fn(bool)) -> Sent {
        let budget = &self.budget;
        let mut queued = budget.lock();
        let mut stopping = false;
        let full = *queued >= self.bound && !budget.gone.load(Ordering::SeqCst);
        if full {
            waits(true);
        }
        while *queued >= self.bound && !budget.gone.load(Ordering::SeqCst) {
            if stop() {
                stopping = true;
                break;
            }
            queued = budget
                .changed
                .wait_timeout(queued, WAIT_POLL)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        if full {
            waits(false);
        }
        if budget.gone.load(Ordering::SeqCst) {
            return Sent::Gone;
        }
        *queued += 1;
        #[cfg(test)]
        budget.peak.fetch_max(*queued, Ordering::SeqCst);
        drop(queued);
        if self.tx.send(Event::Chunk(chunk)).is_err() {
            return Sent::Gone;
        }
        if stopping {
            Sent::Stopping
        } else {
            Sent::Queued
        }
    }
}

impl Events {
    /// The next event, waiting for it; an error once every sender has gone.
    pub(super) fn recv(&self) -> Result<Event, RecvError> {
        let event = self.rx.recv()?;
        if matches!(event, Event::Chunk(_)) {
            let mut queued = self.budget.lock();
            *queued = queued.saturating_sub(1);
            drop(queued);
            self.budget.changed.notify_all();
        }
        Ok(event)
    }

    /// The most chunks that waited at once.
    #[cfg(test)]
    pub(super) fn peak(&self) -> usize {
        self.budget.peak.load(Ordering::SeqCst)
    }
}

impl Drop for Events {
    /// The caller let the call go: a script waiting for room goes on, and what it sends is not kept.
    fn drop(&mut self) {
        self.budget.gone.store(true, Ordering::SeqCst);
        self.budget.changed.notify_all();
    }
}
