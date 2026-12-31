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

//! A queue and a thread for each member that something is sent to, so that one that hangs holds up nobody else: the fan-out has one
//! set of them ([`super::OUTBOX`]) and the messages for one member another ([`super::direct`]). What waits for a member is posted in
//! order, all of it at once, when the post before it is over.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use moqui_lib::sync::{lock, wait_timeout};

use super::ClusterState;

/// How long a member's thread waits for more before it ends. The next message starts another.
const IDLE: Duration = Duration::from_secs(30);

/// What waits for each member, by its address.
pub(super) struct Lanes<T> {
    held: Mutex<HashMap<String, Lane<T>>>,
    ready: Condvar,
}

struct Lane<T> {
    waiting: Option<T>,
    posting: bool,
    /// Its thread is there.
    running: bool,
}

/// How one kind of message goes: where it waits, and what posts it.
pub(super) struct Way<T: 'static> {
    pub(super) name: &'static str,
    pub(super) lanes: fn(&ClusterState) -> &Lanes<T>,
    pub(super) post: fn(&ClusterState, &str, T),
    /// A post to this member panicked, and what it had is lost.
    pub(super) lost: fn(&ClusterState, &str),
}

impl<T> Lanes<T> {
    pub(super) fn new() -> Self {
        Self {
            held: Mutex::new(HashMap::new()),
            ready: Condvar::new(),
        }
    }

    /// Whether nothing waits and nothing is on its way.
    #[cfg(all(test, feature = "cluster-tls"))]
    pub(super) fn is_idle(&self) -> bool {
        lock(&self.held)
            .values()
            .all(|lane| lane.waiting.is_none() && !lane.posting)
    }

    /// Forget what waits for the member at `base`.
    pub(super) fn drop_waiting(&self, base: &str) {
        if let Some(lane) = lock(&self.held).get_mut(base) {
            lane.waiting = None;
        }
    }
}

impl<T: Default + Send> Way<T> {
    /// Change what waits for the member at `base`, and have it posted. The thread that calls this waits for no post.
    pub(super) fn put<R>(&'static self, state: &Arc<ClusterState>, base: &str, change: impl FnOnce(&mut T) -> R) -> R {
        let lanes = (self.lanes)(state);
        let mut held = lock(&lanes.held);
        let lane = held.entry(base.to_string()).or_insert_with(|| Lane {
            waiting: None,
            posting: false,
            running: false,
        });
        let done = change(lane.waiting.get_or_insert_with(T::default));
        if lane.running {
            lanes.ready.notify_all();
            return done;
        }
        let (of, to) = (Arc::clone(state), base.to_string());
        let spawned = std::thread::Builder::new()
            .name(self.name.to_string())
            .spawn(move || self.run(&of, &to));
        match spawned {
            Ok(_) => lane.running = true,
            // it stays for the next try to start the thread
            Err(err) => tracing::error!("the sender thread of a cluster member did not start: {err}"),
        }
        done
    }

    fn run(&self, state: &ClusterState, base: &str) {
        let lanes = (self.lanes)(state);
        loop {
            let waiting = {
                let mut held = lock(&lanes.held);
                let until = Instant::now() + IDLE;
                loop {
                    let Some(lane) = held.get_mut(base) else { return };
                    lane.posting = false;
                    if let Some(waiting) = lane.waiting.take() {
                        lane.posting = true;
                        break waiting;
                    }
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        held.remove(base);
                        return;
                    }
                    held = wait_timeout(&lanes.ready, held, left).0;
                }
            };
            // a panic in one post must not end the thread that every later message to this member waits on
            let post = std::panic::AssertUnwindSafe(|| (self.post)(state, base, waiting));
            if std::panic::catch_unwind(post).is_err() {
                tracing::error!("a post to the cluster member {base} panicked");
                (self.lost)(state, base);
            }
        }
    }
}
