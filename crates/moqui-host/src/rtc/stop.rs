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

//! A stop after a grace, on a thread of its own, for call media, TURN and the SIP engine (plans/Runtime-Config.md RC8):
//! each carries its calls on the ports it holds, so a live stop keeps them through the grace and then lets the ports go
//! and ends the calls at once, as one act. The listener registry's pass only begins it ([`GraceStop::begin`]) and waits
//! for it with the other stops ([`GraceStop::finished`]); "end connections now" ends the grace at once
//! ([`GraceStop::end_now_handle`]).

use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use moqui_lib::sync::lock;

/// A flag that opens once, which threads wait on.
#[derive(Default)]
pub(crate) struct Gate {
    open: Mutex<bool>,
    changed: Condvar,
}

impl Gate {
    pub(crate) fn open(&self) {
        *lock(&self.open) = true;
        self.changed.notify_all();
    }

    /// Wait up to `wait` for it to open; whether it is open.
    pub(crate) fn wait(&self, wait: Duration) -> bool {
        let deadline = Instant::now().checked_add(wait);
        let mut open = lock(&self.open);
        while !*open {
            let left = deadline.map_or(wait, |deadline| deadline.saturating_duration_since(Instant::now()));
            if left.is_zero() {
                return false;
            }
            open = moqui_lib::sync::wait_timeout(&self.changed, open, left).0;
        }
        true
    }
}

/// One stop of an engine: its finish runs once, after the grace or at once, on a thread named for it.
#[derive(Default)]
pub(crate) struct GraceStop {
    /// Opened to end the grace now.
    now: Arc<Gate>,
    /// Opened once the finish has run.
    done: Arc<Gate>,
    thread: Option<JoinHandle<()>>,
    begun: bool,
}

impl GraceStop {
    /// Whether it has begun.
    pub(crate) fn begun(&self) -> bool {
        self.begun
    }

    /// Run `finish` after `grace` (none: at once) on a thread of its own named `name`, then open its done gate. Begun
    /// already, a stop with no grace ends that one's grace now and `finish` is dropped. A thread that does not start
    /// runs `finish` here.
    pub(crate) fn begin(&mut self, name: &str, grace: Option<Duration>, finish: impl FnOnce() + Send + 'static) {
        if self.begun {
            if grace.is_none() {
                self.now.open();
            }
            return;
        }
        self.begun = true;
        if grace.is_none() {
            self.now.open();
        }
        let (now, done) = (Arc::clone(&self.now), Arc::clone(&self.done));
        let wait = grace.unwrap_or_default();
        let finish = Arc::new(Mutex::new(Some(finish)));
        let on_thread = Arc::clone(&finish);
        let label = name.to_string();
        let spawned = std::thread::Builder::new().name(name.to_string()).spawn(move || {
            now.wait(wait);
            if let Some(finish) = lock(&on_thread).take() {
                run_guarded(&label, finish);
            }
            done.open();
        });
        match spawned {
            Ok(thread) => self.thread = Some(thread),
            Err(err) => {
                tracing::error!("{name}: the stop's thread did not start, it stops here at once: {err}");
                if let Some(finish) = lock(&finish).take() {
                    run_guarded(name, finish);
                }
                self.done.open();
            }
        }
    }

    /// What ends the grace now, for "end connections now" asked while it waits.
    pub(crate) fn end_now_handle(&self) -> Arc<dyn Fn() + Send + Sync> {
        let now = Arc::clone(&self.now);
        Arc::new(move || now.open())
    }

    /// Wait up to `wait` for the finish to have run; false when it had not by then.
    pub(crate) fn finished(&self, wait: Duration) -> bool {
        self.done.wait(wait)
    }

    /// Stop now, as a drop does: never begun, `finish` runs here; begun, its grace ends now and its thread is waited for.
    pub(crate) fn end(&mut self, finish: impl FnOnce()) {
        if !self.begun {
            self.begun = true;
            run_guarded("a stop at once", finish);
            self.done.open();
            return;
        }
        self.now.open();
        if let Some(thread) = self.thread.take() {
            if thread.join().is_err() {
                tracing::error!("A call media, TURN or SIP stop's thread panicked");
            }
        }
    }
}

/// Run a stop's `finish`, a panic in it logged naming `name` rather than taken further: its done gate opens all the
/// same, so the registry's wait and a later stop waiting on this one do not wait out their limits.
fn run_guarded(name: &str, finish: impl FnOnce()) {
    if let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(finish)) {
        let text = panic
            .downcast_ref::<&str>()
            .map(ToString::to_string)
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "no message".to_string());
        tracing::error!("{name}: the stop panicked, what it had not done yet is left to the drop: {text}");
    }
}

#[cfg(test)]
#[path = "stop_tests.rs"]
mod tests;
