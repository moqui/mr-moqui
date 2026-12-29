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

//! Sends that are made once for many requests: a service that changes something asks for a send by a key (a user, a
//! room), and the send, which reads what there is by then, is made on a thread of the factory's after the caller's
//! transaction commits, so the caller never waits for it. Of one key at most one is made in a window of two seconds: a
//! request inside the window of the last is folded into one send at its end. `publish#ShellCounts` ([`super::shell`])
//! and `publish#RoomCall` ([`super::room_call`]) send so.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use moqui_lib::error::Error as LibError;
use moqui_lib::sync::{lock, wait_timeout};

use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;

/// At most one send of a key in this time.
const WINDOW: Duration = Duration::from_secs(2);

/// Ask `sends` of the current factory for a send of each of `keys` once the transaction commits: nothing on a rollback,
/// in a sim, or where [`would_deliver`] says nobody listens. With `merge` the window of the last send holds, else each
/// is due at once. The read fence refuses it as a notification on `topic`.
pub(super) fn request_after_commit(
    facade: &EntityFacade,
    sends: fn(&ExecutionContextFactory) -> Arc<Sends>,
    keys: Vec<String>,
    merge: bool,
    topic: &str,
) -> Result<(), LibError> {
    let Some(current) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return Ok(());
    };
    if keys.is_empty() || facade.sim_active() {
        return Ok(());
    }
    crate::entity::fence::check_effect(crate::entity::fence::Effect::Notify, topic)?;
    if !would_deliver(
        current.is_shutting_down(),
        crate::notify::has_listeners(crate::notify::NOTIFICATION_MESSAGE),
        crate::cluster::is_linked(facade),
    ) {
        tracing::debug!("no notification socket or peer to send {topic} of {keys:?} to, or shutting down");
        return Ok(());
    }
    let factory = Arc::downgrade(&current);
    drop(current);
    let requester = |factory: Weak<ExecutionContextFactory>, keys: Vec<String>| {
        move || {
            if let Some(factory) = factory.upgrade() {
                sends(&factory).request(&factory, &keys, merge);
            }
        }
    };
    match facade.default_transactions() {
        Ok(tx) if tx.in_transaction() => {
            if let Err(err) = tx.on_commit(requester(factory.clone(), keys.clone())) {
                tracing::error!("Could not wait for the commit to send {topic}, sending now: {err}");
                requester(factory, keys)();
            }
        }
        _ => requester(factory, keys)(),
    }
    Ok(())
}

/// Whether a send would reach anyone: not while the factory shuts down (its database is closing), and only with a
/// notification socket in this process or cluster peers to post to. A command such as `moqui load` has neither, so the
/// EECAs of the records it loads send nothing (and nothing runs after its database closes).
pub fn would_deliver(shutting_down: bool, listening: bool, linked: bool) -> bool {
    !shutting_down && (listening || linked)
}

/// What a request for a send comes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    /// No send in the last window: due now.
    Now,
    /// Due at the end of the window of the last send.
    At(Instant),
    /// A send is already due, and covers this request.
    Folded,
}

#[derive(Clone, Copy, Debug, Default)]
struct Slot {
    sent: Option<Instant>,
    due: Option<Instant>,
}

/// The sends due for each key, at most one of a key in a window. Times are given, so it is tested without a clock.
#[derive(Debug, Default)]
struct Coalescer {
    slots: HashMap<String, Slot>,
}

impl Coalescer {
    /// A request at `now` for the send of `key`.
    fn request(&mut self, key: &str, now: Instant, window: Duration) -> Decision {
        let slot = self.slots.entry(key.to_string()).or_default();
        if slot.due.is_some() {
            return Decision::Folded;
        }
        let due = match slot.sent.and_then(|sent| sent.checked_add(window)) {
            Some(end) if now < end => end,
            _ => now,
        };
        slot.due = Some(due);
        if due <= now {
            Decision::Now
        } else {
            Decision::At(due)
        }
    }

    /// The keys whose send is due at `now`, in order; each counts as sent now.
    fn take_due(&mut self, now: Instant) -> Vec<String> {
        let mut out = Vec::new();
        for (key, slot) in &mut self.slots {
            if slot.due.is_some_and(|due| due <= now) {
                slot.due = None;
                slot.sent = Some(now);
                out.push(key.clone());
            }
        }
        out.sort_unstable();
        out
    }

    /// When the next send is due.
    fn next_due(&self) -> Option<Instant> {
        self.slots.values().filter_map(|slot| slot.due).min()
    }

    /// Forget the keys with nothing due whose last send is a window old, so only recent ones are kept.
    fn forget_old(&mut self, now: Instant, window: Duration) {
        self.slots.retain(|_, slot| {
            slot.due.is_some()
                || slot
                    .sent
                    .and_then(|sent| sent.checked_add(window))
                    .is_some_and(|end| now < end)
        });
    }
}

/// Makes the send of one key.
type Send = fn(&Arc<ExecutionContextFactory>, &str);

/// The sends of one kind of a factory: the coalescer and the thread that makes them, which runs while one is due.
pub(super) struct Sends {
    state: Mutex<State>,
    wake: Condvar,
    /// The thread's name.
    name: &'static str,
    send: Send,
}

struct State {
    coalescer: Coalescer,
    window: Duration,
    running: bool,
    factory: Weak<ExecutionContextFactory>,
}

impl Sends {
    pub(super) fn new(name: &'static str, send: Send) -> Self {
        Self {
            state: Mutex::new(State {
                coalescer: Coalescer::default(),
                window: WINDOW,
                running: false,
                factory: Weak::new(),
            }),
            wake: Condvar::new(),
            name,
            send,
        }
    }

    /// A shorter window, for tests of the sends.
    #[cfg(test)]
    pub(super) fn set_window(&self, window: Duration) {
        lock(&self.state).window = window;
    }

    /// Ask for the send of each key: with `merge` now when none was made in the last window, else once at its end;
    /// without, now. It does not wait: the sends are made on the factory's sender thread, started when one is due and
    /// ended when none is.
    fn request(self: &Arc<Self>, factory: &Arc<ExecutionContextFactory>, keys: &[String], merge: bool) {
        let mut state = lock(&self.state);
        state.factory = Arc::downgrade(factory);
        let now = Instant::now();
        let window = if merge { state.window } else { Duration::ZERO };
        for key in keys {
            state.coalescer.request(key, now, window);
        }
        if !state.running {
            state.running = true;
            let worker = Arc::clone(self);
            let started = std::thread::Builder::new()
                .name(self.name.to_string())
                .spawn(crate::context::framework_thread(move || worker.run()));
            if let Err(err) = started {
                state.running = false;
                tracing::error!("Could not start the sender {}: {err}", self.name);
            }
        }
        drop(state);
        self.wake.notify_all();
    }

    /// The sender thread: send what is due, wait for the next, end when nothing is due or the factory is gone.
    fn run(&self) {
        loop {
            let (due, factory) = {
                let mut state = lock(&self.state);
                loop {
                    let now = Instant::now();
                    let due = state.coalescer.take_due(now);
                    if !due.is_empty() {
                        break (due, state.factory.clone());
                    }
                    let window = state.window;
                    state.coalescer.forget_old(now, window);
                    let Some(next) = state.coalescer.next_due() else {
                        state.running = false;
                        return;
                    };
                    state = wait_timeout(&self.wake, state, next.saturating_duration_since(now)).0;
                }
            };
            let Some(factory) = factory.upgrade().filter(|factory| !factory.is_shutting_down()) else {
                let mut state = lock(&self.state);
                state.coalescer = Coalescer::default();
                state.running = false;
                return;
            };
            for key in &due {
                (self.send)(&factory, key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{would_deliver, Coalescer, Decision, Sends};
    use crate::context::ExecutionContextFactory;
    use moqui_lib::sync::lock;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    const WINDOW: Duration = Duration::from_secs(2);

    /// The counts go to a socket of this process or to cluster peers, and never while the factory shuts down: a command
    /// such as `moqui load` (no socket, no peers) sends nothing for the records it loads.
    #[test]
    fn counts_are_sent_only_where_a_socket_or_a_peer_can_take_them() {
        assert!(would_deliver(false, true, false));
        assert!(would_deliver(false, false, true));
        assert!(!would_deliver(false, false, false), "a command: no socket, no peers");
        assert!(!would_deliver(true, true, true), "shutting down");
    }

    #[test]
    fn a_user_gets_one_send_per_window_and_a_later_request_is_folded_into_one_at_its_end() {
        let start = Instant::now();
        let at = |millis: u64| start + Duration::from_millis(millis);
        let mut coalescer = Coalescer::default();
        assert_eq!(coalescer.request("alice", at(0), WINDOW), Decision::Now);
        // a request before the send is made is the same send
        assert_eq!(coalescer.request("alice", at(10), WINDOW), Decision::Folded);
        assert_eq!(coalescer.take_due(at(20)), ["alice"]);
        assert_eq!(coalescer.next_due(), None);
        // inside the window of that send: due at its end, and the next requests fold into it
        assert_eq!(coalescer.request("alice", at(500), WINDOW), Decision::At(at(2020)));
        assert_eq!(coalescer.request("alice", at(900), WINDOW), Decision::Folded);
        assert_eq!(coalescer.request("alice", at(1900), WINDOW), Decision::Folded);
        assert!(coalescer.take_due(at(1500)).is_empty());
        assert_eq!(coalescer.next_due(), Some(at(2020)));
        assert_eq!(coalescer.take_due(at(2020)), ["alice"]);
        // after a quiet window the next request is due at once
        assert_eq!(coalescer.request("alice", at(5000), WINDOW), Decision::Now);
    }

    /// Without `merge` each request is a send as soon as the one before it is made; with it those inside a window are one.
    #[test]
    fn only_requests_that_merge_wait_for_the_window() {
        static SENT: Mutex<Vec<String>> = Mutex::new(Vec::new());
        let factory = Arc::clone(ExecutionContextFactory::test_context().factory());
        let sends = Arc::new(Sends::new("test-sends", |_, key| lock(&SENT).push(key.to_string())));
        sends.set_window(Duration::from_millis(300));
        let made = |key: &str| lock(&SENT).iter().filter(|sent| *sent == key).count();
        let wait_for = |key: &str, count: usize| {
            let until = Instant::now() + Duration::from_secs(5);
            while made(key) < count && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(2));
            }
            made(key)
        };
        for count in 1..=3 {
            sends.request(&factory, &["small".to_string()], false);
            assert_eq!(wait_for("small", count), count);
        }
        let started = Instant::now();
        sends.request(&factory, &["large".to_string()], true);
        assert_eq!(wait_for("large", 1), 1);
        for _ in 0..3 {
            sends.request(&factory, &["large".to_string()], true);
        }
        assert_eq!(wait_for("large", 2), 2);
        assert!(started.elapsed() >= Duration::from_millis(300), "at the window's end");
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(made("large"), 2, "the three were one");
    }

    #[test]
    fn users_are_coalesced_apart_and_old_ones_are_forgotten() {
        let start = Instant::now();
        let at = |millis: u64| start + Duration::from_millis(millis);
        let mut coalescer = Coalescer::default();
        assert_eq!(coalescer.request("bob", at(0), WINDOW), Decision::Now);
        assert_eq!(coalescer.request("alice", at(0), WINDOW), Decision::Now);
        assert_eq!(coalescer.take_due(at(0)), ["alice", "bob"]);
        assert_eq!(coalescer.request("bob", at(100), WINDOW), Decision::At(at(2000)));
        // alice's window is not bob's
        assert_eq!(coalescer.take_due(at(100)), Vec::<String>::new());
        coalescer.forget_old(at(3000), WINDOW);
        // bob still has a send due, alice is forgotten
        assert_eq!(coalescer.slots.len(), 1);
        assert_eq!(coalescer.take_due(at(3000)), ["bob"]);
        coalescer.forget_old(at(6000), WINDOW);
        assert!(coalescer.slots.is_empty());
    }
}
