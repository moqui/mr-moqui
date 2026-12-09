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

//! The call recordings' exports drain (plans/Media.md §2.4; docs/interfaces/Call-Recording.md, Export and playback): an
//! export can take as long as its recording and more, so none runs on a service worker. One thread of this process,
//! started when an export is asked for (`drain#RecordingExports`) and ending when none is waiting, claims the waiting
//! exports oldest first (`claim#RecordingExport`: one running for each user at a time, the claim locked so two servers
//! never take the same one) and runs each on a framework thread of its own as its requester (`run#RecordingExport`), at
//! most `media@workers` at once, as many as there are helpers. An export the helpers were too busy for goes back to
//! waiting and the drain tries again a little later. The same file in a build without the `media` feature, where no
//! export is ever asked for (export#Recording refuses `notAvailable`).

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use moqui_core::context::{framework_thread, ExecutionContextFactory};
use moqui_core::service::call::{sync_with_owned, CallOptions};
use moqui_lib::object::{to_plain_string, Value};

const CLAIM: &str = "org.moqui.call.CallRecordingServices.claim#RecordingExport";
const RUN: &str = "org.moqui.call.CallRecordingServices.run#RecordingExport";
/// How long the drain sleeps between looks while exports run (a woken drain looks at once).
const IDLE_WAIT: Duration = Duration::from_secs(15);
/// How long it waits before claiming again after an export found every helper busy.
const BUSY_BACKOFF: Duration = Duration::from_secs(30);

#[derive(Default)]
struct State {
    /// The drain's thread runs.
    thread: bool,
    /// Exports running.
    active: usize,
    /// Woken since it last looked.
    woken: bool,
    /// No claim before this (an export found the helpers busy).
    backoff_until: Option<Instant>,
}

#[derive(Default)]
struct Drain {
    state: Mutex<State>,
    changed: Condvar,
}

fn drain() -> &'static Drain {
    static DRAIN: OnceLock<Drain> = OnceLock::new();
    DRAIN.get_or_init(Drain::default)
}

fn lock(mutex: &Mutex<State>) -> MutexGuard<'_, State> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The exports run at once: `media@workers`, the helpers there are.
fn workers() -> usize {
    moqui_core::context::conf_env::setting("media@workers")
        .trim()
        .parse::<usize>()
        .unwrap_or(2)
        .clamp(1, 64)
}

/// Wakes the drain: it looks for waiting exports at once, its thread started when it is not running.
pub(crate) fn wake(factory: &Arc<ExecutionContextFactory>) {
    let drain = drain();
    let mut state = lock(&drain.state);
    state.woken = true;
    drain.changed.notify_all();
    if state.thread {
        return;
    }
    state.thread = true;
    drop(state);
    let weak = Arc::downgrade(factory);
    let spawned = std::thread::Builder::new()
        .name("moqui-recording-exports".to_string())
        .spawn(framework_thread(move || run(&weak)));
    if let Err(error) = spawned {
        lock(&drain.state).thread = false;
        tracing::error!("The call recordings' exports wait: no thread for their drain: {error}");
    }
}

fn options() -> CallOptions {
    CallOptions {
        disable_authz: true,
        ..CallOptions::default()
    }
}

fn text(answer: &BTreeMap<String, Value>, key: &str) -> String {
    answer.get(key).map(to_plain_string).unwrap_or_default()
}

/// The next waiting export claimed for this drain: its id and its requester's username.
fn claim(factory: &Arc<ExecutionContextFactory>) -> Option<(String, String)> {
    let context = factory.new_context();
    let _entered = context.enter();
    match sync_with_owned(CLAIM, BTreeMap::new(), &options()) {
        Ok(answer) => {
            let id = text(&answer, "callRecordingExportId");
            (!id.is_empty()).then(|| (id, text(&answer, "username")))
        }
        Err(error) => {
            tracing::error!("The call recordings' exports drain could not claim one: {error}");
            None
        }
    }
}

/// Runs a claimed export on a framework thread of its own, as its requester.
fn start(factory: &Arc<ExecutionContextFactory>, id: String, username: String) {
    let factory = Arc::clone(factory);
    let run_id = id.clone();
    let spawned = std::thread::Builder::new()
        .name("moqui-recording-export".to_string())
        .spawn(framework_thread(move || {
            let requeued = {
                let context = factory.new_context();
                let _entered = context.enter();
                if !username.is_empty() {
                    if let Err(error) = moqui_core::user::internal_login_user(&username) {
                        tracing::warn!("Call recording export {run_id} runs with no user: {error}");
                    }
                }
                let parameters = BTreeMap::from([("callRecordingExportId".to_string(), Value::string(&run_id))]);
                match sync_with_owned(RUN, parameters, &options()) {
                    Ok(answer) => matches!(answer.get("requeue"), Some(Value::Bool(true))),
                    Err(error) => {
                        tracing::error!("Call recording export {run_id} failed: {error}");
                        false
                    }
                }
            };
            ended(requeued);
        }));
    if let Err(error) = spawned {
        tracing::error!("Call recording export {id} waits: no thread to run it: {error}");
        ended(true);
    }
}

/// An export ended: room for the next, after a while when the helpers were busy.
fn ended(requeued: bool) {
    let drain = drain();
    let mut state = lock(&drain.state);
    state.active = state.active.saturating_sub(1);
    if requeued {
        state.backoff_until = Some(Instant::now() + BUSY_BACKOFF);
    }
    drain.changed.notify_all();
}

/// The drain's loop: claims while there is room, then sleeps until woken, an export ends, or a while passes; ends when
/// nothing runs, nothing waits and no one woke it.
fn run(factory: &Weak<ExecutionContextFactory>) {
    let drain = drain();
    loop {
        let Some(strong) = factory.upgrade() else {
            lock(&drain.state).thread = false;
            return;
        };
        let mut claimed_all = true;
        loop {
            {
                let state = lock(&drain.state);
                let backing_off = state.backoff_until.is_some_and(|until| Instant::now() < until);
                if state.active >= workers() || backing_off {
                    claimed_all = !backing_off && state.active >= workers();
                    break;
                }
            }
            let Some((id, username)) = claim(&strong) else {
                break;
            };
            lock(&drain.state).active += 1;
            start(&strong, id, username);
        }
        drop(strong);
        let mut state = lock(&drain.state);
        if state.backoff_until.is_some_and(|until| Instant::now() >= until) {
            state.backoff_until = None;
        }
        if state.active == 0 && !state.woken && state.backoff_until.is_none() && claimed_all {
            state.thread = false;
            return;
        }
        state.woken = false;
        let wait = state
            .backoff_until
            .map_or(IDLE_WAIT, |until| until.saturating_duration_since(Instant::now()))
            .max(Duration::from_millis(50));
        drop(
            drain
                .changed
                .wait_timeout(state, wait)
                .unwrap_or_else(PoisonError::into_inner),
        );
    }
}
