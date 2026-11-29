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

//! What a listener's stop waits for on a plain thread (plans/archive/Runtime-Config.md §3.1): its accept loops, each of which
//! holds its port until it ends, and each connection it took until that ends. The listener registry waits for the ports
//! to be let go before it binds the same port again ([`Held::released`]) and for the rest at the end of a pass
//! ([`Held::finished`]). The SMTP listener's, the edge node's conf tunnel ports' and the XMPP server's (its two client
//! ports, and its sessions over them, over WebSocket and tunneled from an edge node).

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::sync::lock;

/// A listener's accept loops and connections, counted while each lasts.
#[derive(Default)]
pub(crate) struct Held {
    counts: Mutex<Counts>,
    changed: Condvar,
}

#[derive(Default)]
struct Counts {
    /// Its accept loops that run, each holding its port.
    loops: usize,
    connections: usize,
}

impl Held {
    /// Count an accept loop until the guard drops: drop it once the loop has let go of its port.
    pub(crate) fn hold_loop(self: &Arc<Self>) -> HeldGuard {
        lock(&self.counts).loops += 1;
        HeldGuard {
            held: Arc::clone(self),
            connection: false,
        }
    }

    /// Count a connection until the guard drops.
    pub(crate) fn hold_connection(self: &Arc<Self>) -> HeldGuard {
        lock(&self.counts).connections += 1;
        HeldGuard {
            held: Arc::clone(self),
            connection: true,
        }
    }

    /// Wait up to `wait`, its stop begun, until its ports are let go; false when they were not by then.
    pub(crate) fn released(&self, wait: Duration) -> bool {
        self.wait(wait, |counts| counts.loops == 0)
    }

    /// Wait up to `wait`, its stop begun, until its loops and every connection they took have ended.
    pub(crate) fn finished(&self, wait: Duration) -> bool {
        self.wait(wait, |counts| counts.loops == 0 && counts.connections == 0)
    }

    /// The connections it holds now.
    pub(crate) fn connections(&self) -> usize {
        lock(&self.counts).connections
    }

    /// Wait up to `wait` until `done` holds of the counts; false when it did not by then.
    fn wait(&self, wait: Duration, done: impl Fn(&Counts) -> bool) -> bool {
        let deadline = Instant::now().checked_add(wait);
        let mut counts = lock(&self.counts);
        while !done(&counts) {
            let left = deadline.map_or(wait, |deadline| deadline.saturating_duration_since(Instant::now()));
            if left.is_zero() {
                return false;
            }
            counts = moqui_lib::sync::wait_timeout(&self.changed, counts, left).0;
        }
        true
    }
}

/// What [`Held`] counts, given back as it drops.
pub(crate) struct HeldGuard {
    held: Arc<Held>,
    connection: bool,
}

impl Drop for HeldGuard {
    fn drop(&mut self) {
        let mut counts = lock(&self.held.counts);
        if self.connection {
            counts.connections = counts.connections.saturating_sub(1);
        } else {
            counts.loops = counts.loops.saturating_sub(1);
        }
        drop(counts);
        self.held.changed.notify_all();
    }
}

#[cfg(test)]
#[path = "held_tests.rs"]
mod tests;
